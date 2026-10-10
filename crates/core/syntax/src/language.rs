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
    pub fn highlight_query(&self) -> Result<&HighlightQuery, &str> {
        self.query
            .get_or_init(|| {
                let source = (self.config.highlights)();
                let query = tree_sitter::Query::new(&self.ts_language(), &source).map_err(|e| {
                    tracing::error!(lang = self.config.id, %e, "highlights query does not compile");
                    e.to_string()
                })?;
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
    by_extension: HashMap<&'static str, usize>,
    by_filename: HashMap<&'static str, usize>,
}

impl LanguageRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rust, TypeScript, TSX, JavaScript, JSX, JSON, Markdown, Python, TOML.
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
            self.by_extension.insert(ext, ix);
        }
        for name in config.filenames {
            self.by_filename.insert(name, ix);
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

    /// Exact file name first, then the extension (case-insensitive). `None` = plain text.
    pub fn for_path(&self, path: &Path) -> Option<Arc<Language>> {
        let name = path.file_name()?.to_str()?;
        if let Some(&ix) = self.by_filename.get(name) {
            return Some(self.languages[ix].clone());
        }
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        self.by_extension
            .get(ext.as_str())
            .map(|&ix| self.languages[ix].clone())
    }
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
        },
        LanguageConfig {
            id: "typescript",
            name: "TypeScript",
            extensions: &["ts", "mts", "cts"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            highlights: typescript_highlights,
        },
        LanguageConfig {
            id: "typescriptreact",
            name: "TypeScript JSX",
            extensions: &["tsx"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_typescript::LANGUAGE_TSX.into(),
            highlights: tsx_highlights,
        },
        LanguageConfig {
            id: "javascript",
            name: "JavaScript",
            extensions: &["js", "mjs", "cjs"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_javascript::LANGUAGE.into(),
            highlights: javascript_highlights,
        },
        LanguageConfig {
            id: "javascriptreact",
            name: "JavaScript JSX",
            extensions: &["jsx"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_javascript::LANGUAGE.into(),
            highlights: javascript_highlights,
        },
        LanguageConfig {
            id: "json",
            name: "JSON",
            extensions: &["json"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_json::LANGUAGE.into(),
            highlights: json_highlights,
        },
        LanguageConfig {
            id: "markdown",
            name: "Markdown",
            extensions: &["md", "markdown"],
            filenames: &[],
            line_comment: None,
            grammar: || tree_sitter_md::LANGUAGE.into(),
            highlights: markdown_highlights,
        },
        LanguageConfig {
            id: "python",
            name: "Python",
            extensions: &["py", "pyi"],
            filenames: &[],
            line_comment: Some("#"),
            grammar: || tree_sitter_python::LANGUAGE.into(),
            highlights: python_highlights,
        },
        LanguageConfig {
            id: "toml",
            name: "TOML",
            extensions: &["toml"],
            filenames: &["Cargo.lock"],
            line_comment: Some("#"),
            grammar: || tree_sitter_toml_ng::LANGUAGE.into(),
            highlights: toml_highlights,
        },
    ]
}
