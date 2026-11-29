use crate::{HighlightId, highlight_id_for_capture};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, OnceLock},
};

/// Static description of a built-in language.
pub struct LanguageConfig {
    /// VS Code language id (`editorLangId`): "rust", "typescriptreact", ….
    pub id: &'static str,
    /// Status bar name: "Rust", "TypeScript JSX", ….
    pub name: &'static str,
    /// Lowercase, without the dot.
    pub extensions: &'static [&'static str],
    /// Exact file names that win over the extension ("Cargo.lock").
    pub filenames: &'static [&'static str],
    pub line_comment: Option<&'static str>,
    pub grammar: fn() -> tree_sitter::Language,
    pub highlights: fn() -> String,
    /// `comments.blockComment` of the bundle's language-configuration.json.
    pub block_comment: Option<(&'static str, &'static str)>,
    /// The crate query's patterns are written for "the last matching pattern wins" (the C,
    /// C++, Java and Ruby queries start with a generic `(identifier) @variable`). The painter
    /// keeps the EARLIEST pattern for identical ranges, so [`Language::highlight_query`]
    /// compiles [`reverse_patterns`] of the query instead. Extra patterns for such a language
    /// are APPENDED to the crate query (they become first once reversed).
    pub last_pattern_wins: bool,
}

/// A compiled highlights query and the vocabulary id of each of its captures.
pub struct HighlightQuery {
    pub query: tree_sitter::Query,
    /// Indexed by capture index.
    pub capture_ids: Vec<Option<HighlightId>>,
}

pub struct Language {
    pub config: LanguageConfig,
    query: OnceLock<Result<HighlightQuery, String>>,
}

impl Language {
    pub fn new(config: LanguageConfig) -> Self {
        Self {
            config,
            query: OnceLock::new(),
        }
    }

    pub fn ts_language(&self) -> tree_sitter::Language {
        (self.config.grammar)()
    }

    /// Compiled on first use (compiling every query at startup costs ~100 ms per language in
    /// debug builds). A query that fails to compile is reported once and stays an error.
    ///
    /// Patterns with an `#is?` or `#is-not?` predicate are disabled: they test properties
    /// (`local`: the identifier is a local variable) that only a locals query can answer, and
    /// `tree_sitter::Query` does not filter on them, so such a pattern would match every node
    /// of its kind (Ruby's `((identifier) @function.method (#is-not? local))` would paint every
    /// variable as a method call).
    pub fn highlight_query(&self) -> Result<&HighlightQuery, &str> {
        self.query
            .get_or_init(|| {
                let mut source = (self.config.highlights)();
                if self.config.last_pattern_wins {
                    source = reverse_patterns(&source);
                }
                let mut query =
                    tree_sitter::Query::new(&self.ts_language(), &source).map_err(|e| {
                        tracing::error!(lang = self.config.id, %e, "highlights query does not compile");
                        e.to_string()
                    })?;
                for i in 0..query.pattern_count() {
                    if !query.property_predicates(i).is_empty() {
                        query.disable_pattern(i);
                    }
                }
                let capture_ids = query
                    .capture_names()
                    .iter()
                    .map(|n| highlight_id_for_capture(n))
                    .collect();
                Ok(HighlightQuery { query, capture_ids })
            })
            .as_ref()
            .map_err(String::as_str)
    }
}

impl std::fmt::Debug for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Language")
            .field("id", &self.config.id)
            .finish()
    }
}

#[derive(Debug, Default)]
pub struct LanguageRegistry {
    languages: Vec<Arc<Language>>,
    /// Lowercase extension text, dots inside kept (`h.in`, `csproj.user`, `bashrc`). VS Code
    /// matches an extension against the end of the lowercased file name, so `a.h.in` and the
    /// dotfile `.bashrc` both match by the text after one of their dots, longest first.
    by_extension: HashMap<String, usize>,
    /// Each file name as given and ASCII-lowercased (VS Code compares names ignoring case).
    by_filename: HashMap<String, usize>,
}

impl LanguageRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rust, TypeScript, TSX, JavaScript, JSX, JSON, Markdown, Python, TOML, HTML, CSS.
    pub fn builtin() -> Self {
        let mut reg = Self::new();
        for config in crate::language::builtin_configs() {
            reg.add(config);
        }
        reg
    }

    pub fn add(&mut self, config: LanguageConfig) {
        let ix = self.languages.len();
        for ext in config.extensions {
            self.by_extension.insert(ext.to_ascii_lowercase(), ix);
        }
        for name in config.filenames {
            self.by_filename.insert(name.to_string(), ix);
            self.by_filename
                .entry(name.to_ascii_lowercase())
                .or_insert(ix);
        }
        self.languages.push(Arc::new(Language::new(config)));
    }

    pub fn languages(&self) -> &[Arc<Language>] {
        &self.languages
    }

    pub fn by_id(&self, id: &str) -> Option<Arc<Language>> {
        self.languages.iter().find(|l| l.config.id == id).cloned()
    }

    /// The language a first line names: a `#!` interpreter line (`python`, `node`, `deno`,
    /// `bun`, `ts-node`, `tsx`). `None` when it names none of ours.
    pub fn for_first_line(&self, line: &str) -> Option<Arc<Language>> {
        let rest = line.strip_prefix("#!")?.trim();
        let mut words = rest.split_whitespace();
        let mut program = words.next()?.rsplit('/').next()?;
        if program == "env" {
            // `env -S node`, `env VAR=1 python3`: the first word that is not an option or a
            // variable assignment.
            program = words.find(|w| !w.starts_with('-') && !w.contains('='))?;
        }
        let id = match program {
            p if p.starts_with("python") => "python",
            "node" | "nodejs" | "deno" | "bun" => "javascript",
            "ts-node" | "tsx" => "typescript",
            _ => return None,
        };
        self.by_id(id)
    }

    /// The file name exactly, then ASCII-lowercased, then the text after each `.` of the
    /// lowercased name from the leftmost dot on, so the longest extension wins (`a.h.in` is
    /// `h.in` before `in`; `.bashrc` is `bashrc`). `None` = plain text.
    pub fn for_path(&self, path: &Path) -> Option<Arc<Language>> {
        let name = path.file_name()?.to_str()?;
        let lower = name.to_ascii_lowercase();
        let ix = self
            .by_filename
            .get(name)
            .or_else(|| self.by_filename.get(&lower))
            .or_else(|| {
                lower
                    .match_indices('.')
                    .find_map(|(i, _)| self.by_extension.get(&lower[i + 1..]))
            })?;
        Some(self.languages[*ix].clone())
    }
}

/// Reverses the order of the top-level patterns of a tree-sitter query, so that a query
/// written for "the last matching pattern wins" works with a painter that keeps the earliest.
///
/// A pattern starts at the first token outside whitespace and comments and ends at the end
/// of the line on which its brackets (`(` `[` against `)` `]`, outside strings and `;`
/// comments) balance again, so a capture, quantifier or predicate on that line belongs to
/// it. Comment lines directly above a pattern go with it; blank lines and other comments are
/// dropped. A line starting with `@`, `?`, `*` or `+` outside a pattern joins the previous
/// one. Unbalanced text never panics: an unclosed pattern runs to the end, and a stray closer
/// is ignored.
pub fn reverse_patterns(query_src: &str) -> String {
    let mut blocks: Vec<String> = Vec::new();
    let mut pending = String::new();
    let mut open: Option<String> = None;
    let mut depth = 0usize;
    let mut in_string = false;
    for line in query_src.split_inclusive('\n') {
        if open.is_none() && !in_string {
            let trimmed = line.trim_start();
            if trimmed.is_empty() {
                pending.clear();
                continue;
            }
            if trimmed.starts_with(';') {
                pending.push_str(line);
                continue;
            }
            if trimmed.starts_with(['@', '?', '*', '+'])
                && let Some(last) = blocks.last_mut()
            {
                last.push_str(&pending);
                pending.clear();
                open = Some(std::mem::take(last));
                blocks.pop();
            } else {
                open = Some(std::mem::take(&mut pending));
            }
        }
        let block = open.get_or_insert_with(String::new);
        block.push_str(line);
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            if in_string {
                match c {
                    '\\' => {
                        chars.next();
                    }
                    '"' => in_string = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => in_string = true,
                ';' => break,
                '(' | '[' => depth += 1,
                ')' | ']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        if depth == 0 && !in_string {
            blocks.extend(open.take());
        }
    }
    blocks.extend(open);
    let mut out = String::with_capacity(query_src.len() + 1);
    for block in blocks.iter().rev() {
        out.push_str(block);
        if !block.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

/// Patterns prepended to a crate query. For identical ranges the earliest pattern wins, so
/// these refine the crate's captures (VS Code colours control-flow keywords differently).
/// VS Code's Rust grammar scopes `let`/`mod`/`extern`/`struct`/`enum`/`trait`/`type` as
/// `storage.type` and `const`/`static`/`pub`/`mut` as `storage.modifier`; `fn`, `impl`,
/// `use`… stay `keyword.other`.
const RUST_EXTRA: &str = r#"["if" "else" "match" "loop" "while" "for" "in" "return" "break" "continue" "yield"] @keyword.control
["let" "mod" "extern" "struct" "enum" "trait" "type"] @keyword.storage.type
["const" "static" "pub"] @keyword.storage.modifier
(mutable_specifier) @keyword.storage.modifier
(integer_literal) @number
(float_literal) @number
(boolean_literal) @boolean
"#;
/// VS Code's JavaScript/TypeScript grammars scope `var`/`let`/`const`, `function`, `class`,
/// `get`/`set` and `=>` as `storage.type` and `static`/`async`/`extends` as
/// `storage.modifier`; `export` is `keyword.control.export`.
const JS_EXTRA: &str = r#"["var" "let" "const" "function" "class" "get" "set" "=>"] @keyword.storage.type
["static" "async" "extends"] @keyword.storage.modifier
["if" "else" "switch" "case" "default" "for" "in" "of" "while" "do" "return" "break" "continue" "try" "catch" "finally" "throw" "await" "yield" "import" "export" "from"] @keyword.control
"#;
/// TypeScript only: `interface`, type aliases' `type`, `enum`, `namespace`/`module` and
/// `accessor` are `storage.type`; `abstract`/`declare`/`override`/`public`/`protected`/
/// `private`/`readonly` and `implements` are `storage.modifier`.
const TS_EXTRA: &str = r#"["interface" "enum" "namespace" "module" "accessor"] @keyword.storage.type
(type_alias_declaration "type" @keyword.storage.type)
["abstract" "declare" "override" "public" "protected" "private" "readonly" "implements"] @keyword.storage.modifier
"#;
/// MagicPython scopes `(async) def`, `class` and `lambda` as `storage.type` and
/// `global`/`nonlocal` as `storage.modifier.declaration`.
const PY_EXTRA: &str = r#"["def" "class" "lambda"] @keyword.storage.type
(function_definition "async" @keyword.storage.type)
["global" "nonlocal"] @keyword.storage.modifier
["if" "elif" "else" "for" "in" "while" "return" "break" "continue" "try" "except" "finally" "raise" "with" "yield" "await" "import" "from" "pass"] @keyword.control
"#;

/// tree-sitter-html gives tag delimiters `punctuation.bracket`; VS Code scopes them
/// `punctuation.definition.tag` (#808080). A doctype is `<!` + tag + attribute colours in VS
/// Code; the crate's whole-node `@constant` is replaced by the attribute colour for its
/// unparsed tail. Quoted attribute values are strings with their quotes, and a character
/// reference is `constant.character.entity` (keyword colours in the dark themes).
const HTML_EXTRA: &str = r#"["<" ">" "</" "/>" "<!"] @punctuation.tag
(doctype) @attribute
(doctype "doctype" @tag)
(quoted_attribute_value) @string
(entity) @constant.character
"#;
/// VS Code's CSS grammar: selectors (and their `.` `#` `:` `::`) #D7BA7D, property names
/// `support.type.property-name`, plain values `support.constant.property-value`, colours
/// `constant.other.color`, units `keyword.other.unit`, at-rules `keyword.control.at-rule`,
/// functions `support.function`, keyframe offsets `entity.other.keyframe-offset`. A keyframes
/// name (`variable.parameter.keyframe-list`, #9CDCFE in both dark themes) takes the
/// attribute colour, which is the same.
const CSS_EXTRA: &str = r##"(tag_name) @selector.tag
(class_name) @selector.class
(id_name) @selector.class
(class_selector "." @selector.class)
(id_selector "#" @selector.class)
(pseudo_class_selector ":" @selector.class)
(pseudo_element_selector "::" @selector.class)
(property_name) @property.name
(feature_name) @property.name
(plain_value) @constant.value
(color_value) @constant.value
(color_value "#" @constant.value)
(from) @selector.keyframe
(to) @selector.keyframe
(unit) @number.unit
(integer_value) @number
(float_value) @number
(function_name) @function.builtin
(keyframes_name) @attribute
["@media" "@import" "@charset" "@namespace" "@supports" "@keyframes" (at_keyword)] @keyword.control
"##;

fn rust_highlights() -> String {
    format!("{RUST_EXTRA}{}", tree_sitter_rust::HIGHLIGHTS_QUERY)
}
fn javascript_highlights() -> String {
    format!(
        "{JS_EXTRA}{}\n{}",
        tree_sitter_javascript::HIGHLIGHT_QUERY,
        tree_sitter_javascript::JSX_HIGHLIGHT_QUERY
    )
}
/// tree-sitter-typescript's query only adds TS-specific patterns on top of JavaScript's.
fn typescript_highlights() -> String {
    format!(
        "{TS_EXTRA}{JS_EXTRA}{}\n{}",
        tree_sitter_javascript::HIGHLIGHT_QUERY,
        tree_sitter_typescript::HIGHLIGHTS_QUERY
    )
}
fn tsx_highlights() -> String {
    format!(
        "{TS_EXTRA}{JS_EXTRA}{}\n{}\n{}",
        tree_sitter_javascript::HIGHLIGHT_QUERY,
        tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
        tree_sitter_typescript::HIGHLIGHTS_QUERY
    )
}
fn json_highlights() -> String {
    tree_sitter_json::HIGHLIGHTS_QUERY.to_string()
}
fn markdown_highlights() -> String {
    tree_sitter_md::HIGHLIGHT_QUERY_BLOCK.to_string()
}
fn python_highlights() -> String {
    format!("{PY_EXTRA}{}", tree_sitter_python::HIGHLIGHTS_QUERY)
}
fn toml_highlights() -> String {
    tree_sitter_toml_ng::HIGHLIGHTS_QUERY.to_string()
}

fn html_highlights() -> String {
    format!("{HTML_EXTRA}{}", tree_sitter_html::HIGHLIGHTS_QUERY)
}
fn css_highlights() -> String {
    format!("{CSS_EXTRA}{}", tree_sitter_css::HIGHLIGHTS_QUERY)
}

fn builtin_configs() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            id: "rust",
            name: "Rust",
            extensions: &["rs"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_rust::LANGUAGE.into(),
            highlights: rust_highlights,
            block_comment: Some(("/*", "*/")),
            last_pattern_wins: false,
        },
        LanguageConfig {
            id: "typescript",
            name: "TypeScript",
            extensions: &["ts", "mts", "cts"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            highlights: typescript_highlights,
            block_comment: Some(("/*", "*/")),
            last_pattern_wins: false,
        },
        LanguageConfig {
            id: "typescriptreact",
            name: "TypeScript JSX",
            extensions: &["tsx"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_typescript::LANGUAGE_TSX.into(),
            highlights: tsx_highlights,
            block_comment: Some(("/*", "*/")),
            last_pattern_wins: false,
        },
        LanguageConfig {
            id: "javascript",
            name: "JavaScript",
            extensions: &["js", "mjs", "cjs"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_javascript::LANGUAGE.into(),
            highlights: javascript_highlights,
            block_comment: Some(("/*", "*/")),
            last_pattern_wins: false,
        },
        LanguageConfig {
            id: "javascriptreact",
            name: "JavaScript JSX",
            extensions: &["jsx"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_javascript::LANGUAGE.into(),
            highlights: javascript_highlights,
            block_comment: Some(("/*", "*/")),
            last_pattern_wins: false,
        },
        LanguageConfig {
            id: "json",
            name: "JSON",
            extensions: &["json"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_json::LANGUAGE.into(),
            highlights: json_highlights,
            block_comment: Some(("/*", "*/")),
            last_pattern_wins: false,
        },
        LanguageConfig {
            id: "markdown",
            name: "Markdown",
            extensions: &["md", "markdown"],
            filenames: &[],
            line_comment: None,
            grammar: || tree_sitter_md::LANGUAGE.into(),
            highlights: markdown_highlights,
            block_comment: Some(("<!--", "-->")),
            last_pattern_wins: false,
        },
        LanguageConfig {
            id: "python",
            name: "Python",
            extensions: &["py", "pyi"],
            filenames: &[],
            line_comment: Some("#"),
            grammar: || tree_sitter_python::LANGUAGE.into(),
            highlights: python_highlights,
            block_comment: Some(("\"\"\"", "\"\"\"")),
            last_pattern_wins: false,
        },
        LanguageConfig {
            id: "toml",
            name: "TOML",
            extensions: &["toml"],
            filenames: &["Cargo.lock"],
            line_comment: Some("#"),
            grammar: || tree_sitter_toml_ng::LANGUAGE.into(),
            highlights: toml_highlights,
            block_comment: None,
            last_pattern_wins: false,
        },
        // extensions/html/package.json, language-configuration.json
        LanguageConfig {
            id: "html",
            name: "HTML",
            extensions: &[
                "html", "htm", "shtml", "xhtml", "xht", "mdoc", "jsp", "asp", "aspx", "jshtm",
                "volt", "ejs", "rhtml",
            ],
            filenames: &[],
            line_comment: None,
            grammar: || tree_sitter_html::LANGUAGE.into(),
            highlights: html_highlights,
            block_comment: Some(("<!--", "-->")),
            last_pattern_wins: false,
        },
        // extensions/css/package.json, language-configuration.json
        LanguageConfig {
            id: "css",
            name: "CSS",
            extensions: &["css"],
            filenames: &[],
            line_comment: None,
            grammar: || tree_sitter_css::LANGUAGE.into(),
            highlights: css_highlights,
            block_comment: Some(("/*", "*/")),
            last_pattern_wins: false,
        },
    ]
}
