//! VS Code snippet files (`FKe`, 1.143.0), lazy per-language loading (R1), unknown-variable
//! rewrite (T15-15), `include`/`exclude` globs (T15-11), and the bounded snippet completion
//! matcher (`WKe`, R3).
use crate::{language_config::BracketConfig, snippet::Snippet, word_definition};
use globset::{GlobBuilder, GlobMatcher};
use std::{
    cell::{Cell, OnceCell},
    collections::{BTreeMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Maximum size of a single user/workspace snippet file (R1 deviation: 1 MiB cap).
pub const MAX_SNIPPET_FILE_BYTES: u64 = 1024 * 1024;
/// Maximum entries read from one snippet folder (R1 deviation: 1 000 entries cap).
pub const MAX_SNIPPET_FOLDER_ENTRIES: usize = 1_000;

/// The 39 known snippet variable names (`OZo`, 1.143.0 WB ~3117500; `Xjo` in 1.141.0).
pub const KNOWN_VARIABLES: &[&str] = &[
    "CURRENT_YEAR",
    "CURRENT_YEAR_SHORT",
    "CURRENT_MONTH",
    "CURRENT_DATE",
    "CURRENT_HOUR",
    "CURRENT_MINUTE",
    "CURRENT_SECOND",
    "CURRENT_MILLISECOND",
    "CURRENT_DAY_NAME",
    "CURRENT_DAY_NAME_SHORT",
    "CURRENT_MONTH_NAME",
    "CURRENT_MONTH_NAME_SHORT",
    "CURRENT_SECONDS_UNIX",
    "CURRENT_MILLISECONDS_UNIX",
    "CURRENT_TIMEZONE_OFFSET",
    "CURRENT_TIMEZONE_NAME",
    "SELECTION",
    "CLIPBOARD",
    "TM_SELECTED_TEXT",
    "TM_CURRENT_LINE",
    "TM_CURRENT_WORD",
    "TM_LINE_INDEX",
    "TM_LINE_NUMBER",
    "TM_FILENAME",
    "TM_FILENAME_BASE",
    "TM_DIRECTORY",
    "TM_DIRECTORY_BASE",
    "TM_FILEPATH",
    "CURSOR_INDEX",
    "CURSOR_NUMBER",
    "RELATIVE_FILEPATH",
    "BLOCK_COMMENT_START",
    "BLOCK_COMMENT_END",
    "LINE_COMMENT",
    "WORKSPACE_NAME",
    "WORKSPACE_FOLDER",
    "RANDOM",
    "RANDOM_HEX",
    "UUID",
];

/// `snippetSource` in the bundle: 1 user, 2 workspace, 3 extension (the built-ins).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SnippetSource {
    User = 1,
    Workspace = 2,
    Extension = 3,
}

/// One snippet of a file (the bundle's `dEe` / `cxe`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSnippet {
    pub name: String,
    /// `""` when the entry has none; one entry with several prefixes makes several snippets.
    pub prefix: String,
    pub prefix_low: String,
    pub description: String,
    pub body: String,
    /// `codeSnippet` (T15-15): `body` with unknown default-less variables rewritten to placeholders.
    pub code_snippet: String,
    /// Empty: every language.
    pub scopes: Vec<String>,
    pub is_file_template: bool,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub source: SnippetSource,
    /// "User Snippet", "Global User Snippet", "Workspace Snippet", or the extension's display name.
    pub source_label: String,
}

impl FileSnippet {
    /// Whether this snippet applies to `path` under its `include`/`exclude` globs (T15-11).
    /// Exclude is checked first; a glob with `/` matches the full path, otherwise the basename;
    /// case-insensitive. `None` path includes everything.
    pub fn is_file_included(&self, path: Option<&Path>) -> bool {
        if self.include.is_empty() && self.exclude.is_empty() {
            return true;
        }
        let Some(path) = path else {
            return true;
        };
        let full = path.to_string_lossy().replace('\\', "/");
        let base = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let matches = |pat: &str| -> bool {
            let pat = pat.replace('\\', "/");
            let has_slash = pat.contains('/');
            let effective = if has_slash && !pat.starts_with('/') && !pat.starts_with("**/") {
                format!("**/{pat}")
            } else {
                pat
            };
            let Ok(glob) = GlobBuilder::new(&effective).case_insensitive(true).build() else {
                return false;
            };
            let matcher: GlobMatcher = glob.compile_matcher();
            if has_slash {
                matcher.is_match(&full)
            } else {
                matcher.is_match(&base)
            }
        };
        if self.exclude.iter().any(|p| matches(p)) {
            return false;
        }
        if !self.include.is_empty() && !self.include.iter().any(|p| matches(p)) {
            return false;
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SnippetFileKind {
    /// `<language>.json` in the user snippets folder.
    UserLanguage { language: String },
    /// `*.code-snippets` in the user snippets folder.
    UserGlobal,
    /// `*.code-snippets` in `<folder>/.vscode`.
    Workspace,
    /// A built-in file contributed for `scopes` by an extension (T15-04).
    Builtin {
        scopes: &'static [&'static str],
        display_name: &'static str,
    },
}

impl SnippetFileKind {
    pub fn source(&self) -> SnippetSource {
        match self {
            Self::UserLanguage { .. } | Self::UserGlobal => SnippetSource::User,
            Self::Workspace => SnippetSource::Workspace,
            Self::Builtin { .. } => SnippetSource::Extension,
        }
    }

    fn label(&self) -> &str {
        match self {
            // 1.143.0 nls 24244 / 24245 / 24246 (1.141.0: 22653 / 22654 / 22655).
            Self::UserLanguage { .. } => "User Snippet",
            Self::UserGlobal => "Global User Snippet",
            Self::Workspace => "Workspace Snippet",
            Self::Builtin { display_name, .. } => display_name,
        }
    }

    fn may_match_language(&self, language: &str) -> bool {
        match self {
            // `_filepathSelect`: exact match, no dotted fallback.
            Self::UserLanguage { language: lang } => lang == language,
            // Scopes live inside the file.
            Self::UserGlobal | Self::Workspace => true,
            Self::Builtin { scopes, .. } => lang_matches_scopes(language, scopes),
        }
    }
}

fn lang_matches_scopes<S: AsRef<str>>(language: &str, scopes: &[S]) -> bool {
    if scopes.is_empty() {
        return true;
    }
    let mut cur = language;
    loop {
        if scopes.iter().any(|s| s.as_ref() == cur) {
            return true;
        }
        match cur.rfind('.') {
            Some(dot) => cur = &cur[..dot],
            None => return false,
        }
    }
}

/// Rewrite unknown default-less variables to numbered placeholders (T15-15, `SnippetBodyInsights`).
pub fn rewrite_unknown_variables(body: &str) -> String {
    let mut parsed = Snippet::parse(body, false);
    if parsed.rewrite_unknown_variables(&|name| KNOWN_VARIABLES.contains(&name)) {
        parsed.to_textmate_string()
    } else {
        body.to_string()
    }
}

fn string_or_array_joined(val: &serde_json::Value) -> Option<String> {
    match val {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(item.as_str()?);
            }
            Some(out.join("\n"))
        }
        _ => None,
    }
}

fn string_or_array_vec(val: Option<&serde_json::Value>) -> Vec<String> {
    let Some(val) = val else {
        return Vec::new();
    };
    match val {
        serde_json::Value::String(s) => vec![s.clone()],
        serde_json::Value::Array(arr) => arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

fn parse_one_snippet(
    name: &str,
    obj: &serde_json::Map<String, serde_json::Value>,
    kind: &SnippetFileKind,
    out: &mut Vec<FileSnippet>,
) {
    let Some(body_val) = obj.get("body") else {
        return;
    };
    let Some(body) = string_or_array_joined(body_val) else {
        return;
    };
    let prefixes: Vec<String> = match obj.get("prefix") {
        None => vec![String::new()],
        Some(serde_json::Value::String(s)) => vec![s.clone()],
        Some(serde_json::Value::Array(arr)) => {
            let mut ps = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item.as_str() else {
                    return;
                };
                ps.push(s.to_string());
            }
            if ps.is_empty() {
                vec![String::new()]
            } else {
                ps
            }
        }
        _ => return,
    };
    let description = obj
        .get("description")
        .and_then(string_or_array_joined)
        .unwrap_or_default();
    let scopes: Vec<String> = match kind {
        SnippetFileKind::Builtin { scopes, .. } if !scopes.is_empty() => {
            scopes.iter().map(|s| (*s).to_string()).collect()
        }
        SnippetFileKind::UserLanguage { language } => vec![language.clone()],
        // An extension's file that is for no language in particular says it in each snippet.
        SnippetFileKind::Builtin { .. }
        | SnippetFileKind::UserGlobal
        | SnippetFileKind::Workspace => obj
            .get("scope")
            .and_then(|v| v.as_str())
            .map(|s| {
                s.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
    };
    let is_file_template = obj
        .get("isFileTemplate")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let include = string_or_array_vec(obj.get("include"));
    let exclude = string_or_array_vec(obj.get("exclude"));
    let code_snippet = rewrite_unknown_variables(&body);
    let source = kind.source();
    let source_label = kind.label().to_string();

    for prefix in prefixes {
        let prefix_low = prefix.to_lowercase();
        out.push(FileSnippet {
            name: name.to_string(),
            prefix,
            prefix_low,
            description: description.clone(),
            body: body.clone(),
            code_snippet: code_snippet.clone(),
            scopes: scopes.clone(),
            is_file_template,
            include: include.clone(),
            exclude: exclude.clone(),
            source,
            source_label: source_label.clone(),
        });
    }
}

fn is_truthy_body(obj: &serde_json::Map<String, serde_json::Value>) -> bool {
    match obj.get("body") {
        None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => false,
        Some(serde_json::Value::String(s)) => !s.is_empty(),
        Some(serde_json::Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(_) => true,
    }
}

pub fn parse_snippet_file(src: &str, kind: &SnippetFileKind) -> Vec<FileSnippet> {
    // T15-08: strip UTF-8 BOM before JSONC stripping.
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let stripped = nv_jsonc::strip_comments(src);
    let Ok(serde_json::Value::Object(root)) = serde_json::from_str(&stripped) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, val) in &root {
        let Some(obj) = val.as_object() else {
            continue;
        };
        if is_truthy_body(obj) {
            parse_one_snippet(name, obj, kind, &mut out);
        } else {
            // One-level group.
            for (sub_name, sub_val) in obj {
                if let Some(sub_obj) = sub_val.as_object()
                    && is_truthy_body(sub_obj)
                {
                    parse_one_snippet(sub_name, sub_obj, kind, &mut out);
                }
            }
        }
    }
    out
}

enum LazyContent {
    Static(&'static str),
    Owned(String),
    Path(PathBuf),
}

struct LazyFile {
    kind: SnippetFileKind,
    content: LazyContent,
    parsed: OnceCell<Vec<Arc<FileSnippet>>>,
}

impl LazyFile {
    fn get_or_parse(&self, parse_count: &Cell<usize>) -> &[Arc<FileSnippet>] {
        self.parsed
            .get_or_init(|| {
                parse_count.set(parse_count.get() + 1);
                let items = match &self.content {
                    LazyContent::Static(s) => parse_snippet_file(s, &self.kind),
                    LazyContent::Owned(s) => parse_snippet_file(s, &self.kind),
                    LazyContent::Path(path) => match std::fs::metadata(path) {
                        Ok(meta) if meta.len() > MAX_SNIPPET_FILE_BYTES => Vec::new(),
                        Ok(_) => match std::fs::read_to_string(path) {
                            Ok(src) => parse_snippet_file(&src, &self.kind),
                            Err(_) => Vec::new(),
                        },
                        Err(_) => Vec::new(),
                    },
                };
                items.into_iter().map(Arc::new).collect()
            })
            .as_slice()
    }
}

struct BuiltinDef {
    key: &'static str,
    scopes: &'static [&'static str],
    display_name: &'static str,
    src: &'static str,
}

const BUILTINS: &[BuiltinDef] = &[
    BuiltinDef {
        key: "builtin:c",
        scopes: &["c"],
        display_name: "C/C++ Language Basics",
        src: include_str!("../assets/snippets/c.code-snippets"),
    },
    BuiltinDef {
        key: "builtin:cpp",
        scopes: &["cpp"],
        display_name: "C/C++ Language Basics",
        src: include_str!("../assets/snippets/cpp.code-snippets"),
    },
    BuiltinDef {
        key: "builtin:html",
        scopes: &["html"],
        display_name: "HTML Language Basics",
        src: include_str!("../assets/snippets/html.code-snippets"),
    },
    BuiltinDef {
        key: "builtin:java",
        scopes: &["java"],
        display_name: "Java Language Basics",
        src: include_str!("../assets/snippets/java.code-snippets"),
    },
    BuiltinDef {
        key: "builtin:javascript",
        scopes: &["javascript", "javascriptreact"],
        display_name: "JavaScript Language Basics",
        src: include_str!("../assets/snippets/javascript.code-snippets"),
    },
    BuiltinDef {
        key: "builtin:typescript",
        scopes: &["typescript", "typescriptreact"],
        display_name: "TypeScript Language Basics",
        src: include_str!("../assets/snippets/typescript.code-snippets"),
    },
    BuiltinDef {
        key: "builtin:markdown",
        scopes: &["markdown"],
        display_name: "Markdown Language Basics",
        src: include_str!("../assets/snippets/markdown.code-snippets"),
    },
];

/// Lazy per-language snippet store (R1): built-ins and disk files are parsed only when a
/// matching language is requested, and snippets are shared via `Arc`.
#[derive(Default)]
pub struct SnippetSet {
    files: BTreeMap<String, LazyFile>,
    parse_count: Cell<usize>,
}

impl SnippetSet {
    /// Creates a set with the 7 built-in extension snippet files registered lazily (0 parses).
    pub fn builtin() -> SnippetSet {
        let mut files = BTreeMap::new();
        for b in BUILTINS {
            files.insert(
                b.key.to_string(),
                LazyFile {
                    kind: SnippetFileKind::Builtin {
                        scopes: b.scopes,
                        display_name: b.display_name,
                    },
                    content: LazyContent::Static(b.src),
                    parsed: OnceCell::new(),
                },
            );
        }
        SnippetSet {
            files,
            parse_count: Cell::new(0),
        }
    }

    /// Add or replace an in-memory file (parsed lazily on first matching `snippets_for`).
    pub fn set_file(&mut self, key: &str, kind: SnippetFileKind, src: &str) {
        self.files.insert(
            key.to_string(),
            LazyFile {
                kind,
                content: LazyContent::Owned(src.to_string()),
                parsed: OnceCell::new(),
            },
        );
    }

    /// Register a disk snippet file (R1: read and parsed lazily on first matching request).
    pub fn set_lazy_path(&mut self, key: &str, kind: SnippetFileKind, path: PathBuf) {
        self.files.insert(
            key.to_string(),
            LazyFile {
                kind,
                content: LazyContent::Path(path),
                parsed: OnceCell::new(),
            },
        );
    }

    pub fn remove_file(&mut self, key: &str) {
        self.files.remove(key);
    }

    /// Remove every file whose key starts with `keys`.
    pub fn remove_files(&mut self, keys: &str) {
        self.files.retain(|key, _| !key.starts_with(keys));
    }

    /// Remove every file whose snippets have `source`.
    pub fn clear_source(&mut self, source: SnippetSource) {
        self.files.retain(|_, f| f.kind.source() != source);
    }

    /// Drop the cached parse for `key` without re-reading (R1 watch invalidation).
    pub fn invalidate_path(&mut self, key: &str) {
        if let Some(f) = self.files.get_mut(key) {
            f.parsed = OnceCell::new();
        }
    }

    /// Drop cached parses for all files of `source` without re-reading (R1 watch invalidation).
    pub fn invalidate_source(&mut self, source: SnippetSource) {
        for f in self.files.values_mut() {
            if f.kind.source() == source {
                f.parsed = OnceCell::new();
            }
        }
    }

    /// Number of snippet file parses performed so far (for R1 laziness tests).
    pub fn parse_count(&self) -> usize {
        self.parse_count.get()
    }

    /// `getSnippets(languageId)`: selected snippets, sorted by source, source_label, name.
    pub fn snippets_for(&self, language: &str, include_no_prefix: bool) -> Vec<Arc<FileSnippet>> {
        self.snippets_for_path(language, None, include_no_prefix)
    }

    /// `getSnippets(languageId, uri)` with `include`/`exclude` path filtering (T15-11).
    pub fn snippets_for_path(
        &self,
        language: &str,
        path: Option<&Path>,
        include_no_prefix: bool,
    ) -> Vec<Arc<FileSnippet>> {
        let mut out: Vec<Arc<FileSnippet>> = Vec::new();
        for f in self.files.values() {
            if !f.kind.may_match_language(language) {
                continue;
            }
            let snips = f.get_or_parse(&self.parse_count);
            for s in snips {
                if !include_no_prefix && s.prefix.is_empty() {
                    continue;
                }
                let matches_lang = match &f.kind {
                    SnippetFileKind::UserLanguage { language: lang } => lang == language,
                    _ => lang_matches_scopes(language, &s.scopes),
                };
                if matches_lang && s.is_file_included(path) {
                    out.push(Arc::clone(s));
                }
            }
        }
        out.sort_by(|a, b| {
            a.source
                .cmp(&b.source)
                .then_with(|| a.source_label.cmp(&b.source_label))
                .then_with(|| a.name.cmp(&b.name))
        });
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetCompletion {
    pub label: String,
    pub name: String,
    pub detail: String,
    pub sort_text: String,
    pub body: String,
    pub documentation: String,
    pub replace: Range<usize>,
    pub insert: Range<usize>,
}

fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char_boundary(s: &str, mut i: usize) -> usize {
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Subsequence match (`m0e`): every char of `needle` found in order in `haystack`.
fn is_subsequence(needle: &[char], haystack: &[char]) -> bool {
    let mut hi = 0;
    for &nc in needle {
        let mut found = false;
        while hi < haystack.len() {
            if haystack[hi] == nc {
                hi += 1;
                found = true;
                break;
            }
            hi += 1;
        }
        if !found {
            return false;
        }
    }
    true
}

/// `ROe` compare: `a[u..u+w]` vs `prefix_low[u-y..]`, treating out-of-bounds positions in `a`
/// as equal (JS `charCodeAt` returns `NaN`, neither `<` nor `>`).
fn rest_matches(a: &[char], u: usize, prefix_low: &[char], from: usize) -> bool {
    let w = prefix_low.len().saturating_sub(from);
    for i in 0..w {
        let Some(&ac) = a.get(u + i) else {
            break;
        };
        if ac != prefix_low[from + i] {
            return false;
        }
    }
    true
}

fn is_auto_closing_single(brackets: &BracketConfig, open: char, close: char) -> bool {
    let mut obuf = [0u8; 4];
    let mut cbuf = [0u8; 4];
    let os = open.encode_utf8(&mut obuf);
    let cs = close.encode_utf8(&mut cbuf);
    brackets
        .auto_closing_pairs
        .iter()
        .any(|p| p.open == os && p.close == cs)
}

fn make_completion(
    s: &FileSnippet,
    insert: Range<usize>,
    replace: Range<usize>,
) -> SnippetCompletion {
    let desc = if s.description.is_empty() {
        &s.name
    } else {
        &s.description
    };
    let detail = format!("{desc} ({})", s.source_label);
    let sort_text = match s.source {
        SnippetSource::Extension => format!("z-{}", s.prefix),
        SnippetSource::User | SnippetSource::Workspace => format!("a-{}", s.prefix),
    };
    let documentation = Snippet::parse(&s.code_snippet, false).text();
    SnippetCompletion {
        label: s.prefix.clone(),
        name: s.name.clone(),
        detail,
        sort_text,
        body: s.code_snippet.clone(),
        documentation,
        replace,
        insert,
    }
}

/// `WKe.provideCompletionItems` (1.141.0 WB 5503625) with bounded window (R3) and language
/// word definition (G-02 / T15-13).
pub fn snippet_completions(
    snippets: &[Arc<FileSnippet>],
    line: &str,
    cursor: usize,
    trigger: Option<char>,
    language_id: &str,
    brackets: &BracketConfig,
) -> Vec<SnippetCompletion> {
    if snippets.is_empty() {
        return Vec::new();
    }
    let cursor = floor_char_boundary(line, cursor.min(line.len()));
    let max_prefix_chars = snippets
        .iter()
        .map(|s| s.prefix_low.chars().count())
        .max()
        .unwrap_or(0);

    // Find the word at cursor on a bounded slice around `cursor` (±2048 bytes covers ±500 UTF-16).
    const WORD_RADIUS: usize = 2048;
    let word_slice_start = floor_char_boundary(line, cursor.saturating_sub(WORD_RADIUS));
    let word_slice_end = ceil_char_boundary(line, (cursor + WORD_RADIUS).min(line.len()));
    let cursor_word = word_definition::word_at(
        &line[word_slice_start..word_slice_end],
        cursor - word_slice_start,
        language_id,
    )
    .map(|r| word_slice_start + r.start..word_slice_start + r.end);
    let word_start_byte = cursor_word.as_ref().map_or(cursor, |r| r.start);
    let word_end_byte = cursor_word.as_ref().map_or(cursor, |r| r.end);

    // R3 bounded window: walk back `max_prefix_chars` chars from `word_end_byte` (and if inside
    // a word, pull back to that word's start), and forward `max_prefix_chars + 1` chars from `cursor`.
    let mut win_start = word_end_byte;
    let mut back = 0usize;
    for (i, _) in line[..word_end_byte].char_indices().rev() {
        win_start = i;
        back += 1;
        if back >= max_prefix_chars {
            break;
        }
    }
    if win_start > 0 {
        let probe_start = floor_char_boundary(line, win_start.saturating_sub(WORD_RADIUS));
        let probe_end = ceil_char_boundary(line, (win_start + WORD_RADIUS).min(line.len()));
        if let Some(w) = word_definition::word_at(
            &line[probe_start..probe_end],
            win_start - probe_start,
            language_id,
        ) {
            win_start = win_start.min(probe_start + w.start);
        }
    }
    let mut win_end = cursor;
    let mut fwd = 0usize;
    for (i, c) in line[cursor..].char_indices() {
        win_end = cursor + i + c.len_utf8();
        fwd += 1;
        if fwd > max_prefix_chars {
            break;
        }
    }
    win_end = win_end.max(word_end_byte).min(line.len());

    let win = &line[win_start..win_end];
    let mut orig_chars: Vec<char> = Vec::new();
    let mut low_chars: Vec<char> = Vec::new();
    let mut byte_offsets: Vec<usize> = Vec::new();
    for (i, c) in win.char_indices() {
        byte_offsets.push(win_start + i);
        orig_chars.push(c);
        low_chars.push(c.to_lowercase().next().unwrap_or(c));
    }
    byte_offsets.push(win_end);

    let byte_to_ci = |b: usize| -> usize {
        byte_offsets
            .partition_point(|&o| o < b)
            .min(orig_chars.len())
    };
    let u = byte_to_ci(cursor);
    let word_start_ci = byte_to_ci(word_start_byte);
    let word_end_ci = byte_to_ci(word_end_byte);
    let c = &low_chars[..word_end_ci];

    // `_computeSnippetPositions` over the window.
    let mut candidates: Vec<usize> = Vec::new();
    let mut p = 0usize;
    while p < word_start_ci {
        let p_byte = byte_offsets[p];
        if let Some(w) = word_definition::word_at(win, p_byte - win_start, language_id) {
            let e_ci = byte_to_ci(win_start + w.end);
            candidates.push(p);
            if e_ci <= word_start_ci && e_ci > p {
                candidates.push(e_ci);
            }
            p = e_ci + 1;
        } else {
            candidates.push(p);
            p += 1;
        }
    }
    if word_start_ci < word_end_ci || candidates.is_empty() {
        candidates.push(word_start_ci);
    }

    let mut out: Vec<SnippetCompletion> = Vec::new();
    let mut matched: HashSet<usize> = HashSet::new();

    for (idx, s) in snippets.iter().enumerate() {
        if let Some(trig) = trigger
            && !s.prefix.starts_with(trig)
        {
            continue;
        }
        let prefix_low_chars: Vec<char> = s.prefix_low.chars().collect();
        let prefix_starts_ws = prefix_low_chars
            .first()
            .is_some_and(|ch| ch.is_whitespace());

        for &y in &candidates {
            let cand = &c[y..];
            if cand.first().is_some_and(|ch| ch.is_whitespace()) && !prefix_starts_ws {
                continue;
            }
            if !is_subsequence(cand, &prefix_low_chars) {
                continue;
            }
            let typed_len = u.saturating_sub(y);
            let mut replace_end = if typed_len <= prefix_low_chars.len()
                && rest_matches(&low_chars, u, &prefix_low_chars, typed_len)
            {
                (y + prefix_low_chars.len()).min(orig_chars.len())
            } else {
                u
            };
            // Auto-closing single-char pair consumption.
            if let (Some(&open), Some(&close)) = (orig_chars.get(y), orig_chars.get(replace_end))
                && s.prefix.starts_with(open)
                && s.prefix.ends_with(close)
                && is_auto_closing_single(brackets, open, close)
            {
                replace_end += 1;
            }
            let insert = byte_offsets[y]..byte_offsets[u];
            let replace = byte_offsets[y]..byte_offsets[replace_end];
            out.push(make_completion(s, insert, replace));
            matched.insert(idx);
            break;
        }
    }

    // Leftovers when no trigger and (empty line or char before cursor is whitespace).
    let char_before_ws = u > 0 && orig_chars[u - 1].is_whitespace();
    if trigger.is_none() && (line.is_empty() || char_before_ws) {
        for (idx, s) in snippets.iter().enumerate() {
            if matched.contains(&idx) {
                continue;
            }
            let prefix_low_chars: Vec<char> = s.prefix_low.chars().collect();
            let replace_end =
                if !prefix_low_chars.is_empty() && low_chars[u..].starts_with(&prefix_low_chars) {
                    u + prefix_low_chars.len()
                } else {
                    u
                };
            let insert = byte_offsets[u]..byte_offsets[u];
            let replace = byte_offsets[u]..byte_offsets[replace_end];
            out.push(make_completion(s, insert, replace));
        }
    }

    // Stable sort by label (code-unit / byte order).
    out.sort_by(|a, b| a.label.cmp(&b.label));
    out
}
