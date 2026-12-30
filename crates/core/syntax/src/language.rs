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
    /// `filenamePatterns`: globs (`*`, `?`) over the file name, matched ignoring case. A
    /// matching pattern beats any extension; the longest matching pattern wins.
    pub filename_patterns: &'static [&'static str],
    /// `firstLine`, as a `regex` pattern: tried on the first line (without a BOM) when the
    /// file name matched no language. VS Code anchors it with `^` when it does not start
    /// with one (so only the first alternative of `a|b` is anchored).
    pub first_line: Option<&'static str>,
    /// Injection query text (capture protocol: `@injection.content`, `@injection.info`,
    /// `@injection.tag`, or `(#set! injection.language "<id>")`); `None` = no injections.
    pub injections: Option<fn() -> String>,
}

/// A compiled highlights query and the vocabulary id of each of its captures.
pub struct HighlightQuery {
    pub query: tree_sitter::Query,
    /// Indexed by capture index.
    pub capture_ids: Vec<Option<HighlightId>>,
}

/// A compiled injection query and its capture indices.
pub struct InjectionQuery {
    pub query: tree_sitter::Query,
    pub content_capture: Option<u32>,
    pub info_capture: Option<u32>,
    pub tag_capture: Option<u32>,
    pub pattern_languages: Vec<Option<String>>,
}

pub struct Language {
    pub config: LanguageConfig,
    query: OnceLock<Result<HighlightQuery, String>>,
    injection_query: OnceLock<Result<Option<InjectionQuery>, String>>,
    /// `config.first_line`, compiled the first time a first line is tested.
    first_line: OnceLock<Option<regex::Regex>>,
}

impl Language {
    pub fn new(config: LanguageConfig) -> Self {
        Self {
            config,
            query: OnceLock::new(),
            injection_query: OnceLock::new(),
            first_line: OnceLock::new(),
        }
    }

    /// Compiled on first use like [`Language::highlight_query`]; `Ok(None)` when the config
    /// has no injections.
    pub fn injection_query(&self) -> Result<Option<&InjectionQuery>, &str> {
        self.injection_query
            .get_or_init(|| {
                let Some(source_fn) = self.config.injections else {
                    return Ok(None);
                };
                let source = source_fn();
                let query = tree_sitter::Query::new(&self.ts_language(), &source).map_err(|e| {
                    tracing::error!(
                        lang = self.config.id,
                        %e,
                        "injections query does not compile"
                    );
                    e.to_string()
                })?;
                let content_capture = query.capture_index_for_name("injection.content");
                let info_capture = query.capture_index_for_name("injection.info");
                let tag_capture = query.capture_index_for_name("injection.tag");
                let pattern_languages = (0..query.pattern_count())
                    .map(|i| {
                        query
                            .property_settings(i)
                            .iter()
                            .find(|p| p.key.as_ref() == "injection.language")
                            .and_then(|p| p.value.as_ref().map(|v| v.to_string()))
                    })
                    .collect();
                Ok(Some(InjectionQuery {
                    query,
                    content_capture,
                    info_capture,
                    tag_capture,
                    pattern_languages,
                }))
            })
            .as_ref()
            .map(Option::as_ref)
            .map_err(String::as_str)
    }

    /// Whether the language's `firstLine` pattern matches `line`.
    fn matches_first_line(&self, line: &str) -> bool {
        self.first_line
            .get_or_init(|| {
                let source = self.config.first_line?;
                let anchored = if source.starts_with('^') {
                    source.to_string()
                } else {
                    format!("^{source}")
                };
                regex::Regex::new(&anchored).ok()
            })
            .as_ref()
            .is_some_and(|re| re.is_match(line))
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
    /// Lowercased `filenamePatterns`, in registration order.
    patterns: Vec<(String, usize)>,
}

impl LanguageRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rust, TypeScript, TSX, JavaScript, JSX, JSON, Markdown, Python, TOML, HTML, CSS, YAML,
    /// Compose, Shell Script, XML, Go, Java, C, C++, Ruby.
    ///
    /// Hands out the same `Arc<Language>` objects on every call (one process-wide list), so
    /// highlight and injection queries are compiled once per language.
    pub fn builtin() -> Self {
        let mut reg = Self::new();
        for lang in builtin_languages() {
            reg.add_arc(lang.clone());
        }
        reg
    }

    pub fn add(&mut self, config: LanguageConfig) {
        self.add_arc(Arc::new(Language::new(config)));
    }

    fn add_arc(&mut self, lang: Arc<Language>) {
        let ix = self.languages.len();
        for ext in lang.config.extensions {
            self.by_extension.insert(ext.to_ascii_lowercase(), ix);
        }
        for name in lang.config.filenames {
            self.by_filename.insert(name.to_string(), ix);
            self.by_filename
                .entry(name.to_ascii_lowercase())
                .or_insert(ix);
        }
        for pattern in lang.config.filename_patterns {
            self.patterns.push((pattern.to_ascii_lowercase(), ix));
        }
        self.languages.push(lang);
    }

    pub fn languages(&self) -> &[Arc<Language>] {
        &self.languages
    }

    pub fn by_id(&self, id: &str) -> Option<Arc<Language>> {
        self.languages.iter().find(|l| l.config.id == id).cloned()
    }

    /// Look up a built-in language by id from the shared process-wide list.
    pub fn builtin_language(id: &str) -> Option<Arc<Language>> {
        builtin_languages()
            .iter()
            .find(|l| l.config.id == id)
            .cloned()
    }

    /// The language a first line names: a `#!` interpreter line (`python`, `node`, `deno`,
    /// `bun`, `ts-node`, `tsx`), else the bundle's `firstLine` patterns (shell scripts, YAML
    /// `#cloud-config`, XML and SVG, Ruby), the latest registered first as VS Code tries them
    /// (WB `ULr`). A leading BOM is ignored. `None` when it names none of ours.
    pub fn for_first_line(&self, line: &str) -> Option<Arc<Language>> {
        let line = line.strip_prefix('\u{feff}').unwrap_or(line);
        self.for_shebang(line).or_else(|| {
            self.languages
                .iter()
                .rev()
                .find(|l| !line.is_empty() && l.matches_first_line(line))
                .cloned()
        })
    }

    fn for_shebang(&self, line: &str) -> Option<Arc<Language>> {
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
        self.match_path(path).flatten()
    }

    /// The path association, as [`Self::for_path`] finds it: `Some(Some(language))`, or
    /// `Some(None)` for plain text's own extension `.txt` (VS Code registers
    /// `{id:"plaintext",extensions:[".txt"]}`, 1.143.0 WB 627031), or `None` when the path
    /// names no language. A path match ends detection: VS Code reads the first line only when
    /// there is none (`ugn`, WB 5547358).
    pub fn match_path(&self, path: &Path) -> Option<Option<Arc<Language>>> {
        let name = path.file_name()?.to_str()?;
        let lower = name.to_ascii_lowercase();
        let ix = self
            .by_filename
            .get(name)
            .or_else(|| self.by_filename.get(&lower))
            .or_else(|| self.by_pattern(&lower));
        if let Some(ix) = ix {
            return Some(Some(self.languages[*ix].clone()));
        }
        lower.match_indices('.').find_map(|(i, _)| {
            let ext = &lower[i + 1..];
            match self.by_extension.get(ext) {
                Some(ix) => Some(Some(self.languages[*ix].clone())),
                None => (ext == PLAIN_TEXT_EXTENSION).then_some(None),
            }
        })
    }
}

impl LanguageRegistry {
    /// The longest `filenamePatterns` glob that matches `lower` (a lowercased file name);
    /// for equal lengths the one registered last, as VS Code walks its associations from
    /// the last (WB `rgn`).
    fn by_pattern(&self, lower: &str) -> Option<&usize> {
        let mut best: Option<&(String, usize)> = None;
        for entry in self.patterns.iter().rev() {
            if best.is_none_or(|b| entry.0.len() > b.0.len()) && glob_match(&entry.0, lower) {
                best = Some(entry);
            }
        }
        best.map(|(_, ix)| ix)
    }
}

/// `*` (any run) and `?` (one char) over a file name; no path separators are involved.
fn glob_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = name.chars().collect();
    // Wildcard match with one backtrack point (no exponential blow-up on `*a*a*a`).
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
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

/// Plain text's one extension (lowercased, without the dot): VS Code registers `plaintext`
/// with `extensions:[".txt"]` (1.143.0 WB 627031).
const PLAIN_TEXT_EXTENSION: &str = "txt";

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
(regex flags: (regex_flags) @keyword)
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

/// VS Code's YAML grammar scopes every mapping key `entity.name.tag.yaml`; the crate gives a
/// plain key both `string` and `property`. Anchors and aliases: `&`/`*` are
/// `punctuation.definition.anchor/alias` (keyword.control colour), their names
/// `variable.other.anchor/alias`. A block scalar's `|`/`>` is `keyword.control.flow`.
const YAML_EXTRA: &str = r#"(block_mapping_pair key: (flow_node (plain_scalar (string_scalar) @tag)))
(block_mapping_pair key: (flow_node [(double_quote_scalar) (single_quote_scalar)] @tag))
(flow_pair key: (flow_node (plain_scalar (string_scalar) @tag)))
(flow_pair key: (flow_node [(double_quote_scalar) (single_quote_scalar)] @tag))
(block_scalar ["|" ">"] @keyword.control)
(anchor "&" @keyword.control)
(alias "*" @keyword.control)
[(anchor_name) (alias_name)] @variable
"#;
/// VS Code's shell grammar: control words `keyword.control`; `export`/`declare`/`local`/
/// `readonly`/`typeset` `storage.modifier`; builtins `support.function.builtin`; other
/// commands `entity.name.command` (inside `entity.name.function.call`); options
/// `constant.other.option`; bare arguments `string.unquoted`; case patterns `string.regexp`;
/// positional parameters `variable.parameter.positional`; other variables and a bare `$` a
/// variable; `${`/`}` punctuation.
const SHELL_EXTRA: &str = r#"["if" "then" "else" "elif" "fi" "for" "in" "do" "done" "while" "until" "case" "esac" "select"] @keyword.control
["export" "declare" "local" "readonly" "typeset"] @keyword.storage.modifier
"unset" @function.builtin
((command_name) @keyword.control
 (#any-of? @keyword.control "break" "continue" "return"))
((command_name) @function.builtin
 (#any-of? @function.builtin "unfunction" "autoload" "unsetopt" "bindkey" "builtin" "getopts" "command" "declare" "unalias" "history" "unlimit" "typeset" "suspend" "source" "printf" "unhash" "disown" "ulimit" "which" "alias" "false" "print" "shift" "times" "umask" "unset" "read" "type" "exec" "eval" "wait" "echo" "dirs" "jobs" "kill" "hash" "stat" "exit" "test" "trap" "true" "let" "set" "pwd" "cd" "fg" "bg" "fc" ":" "."))
(command_name) @function.command
((simple_expansion "$" @variable.parameter . (variable_name) @_positional)
 (#match? @_positional "^[0-9]$"))
((simple_expansion (variable_name) @variable.parameter)
 (#match? @variable.parameter "^[0-9]$"))
(simple_expansion "$" @variable)
(variable_name) @variable
(expansion ["${" "}"] @punctuation)
(test_operator) @operator
(variable_assignment "=" @operator)
((command argument: (word) @constant.option)
 (#match? @constant.option "^-"))
(command argument: (word) @string)
(for_statement [(word) (number)] @string)
(file_redirect destination: (word) @string)
(case_item value: (_) @string.special)
(case_item ")" @operator)
(number) @number
"#;
/// VS Code's XML grammar: tag delimiters `punctuation.definition.tag`; the declaration's
/// `xml` a tag and its pseudo-attributes attributes; attribute values and CDATA strings
/// with their delimiters; `=` uncoloured; references `constant.character.entity`.
const XML_EXTRA: &str = r#"["<" ">" "</" "/>" "<?" "?>"] @punctuation.tag
(XMLDecl "xml" @tag)
(XMLDecl ["version" "encoding" "standalone"] @attribute)
(XMLDecl ["\"" "'"] @string)
(XMLDecl "=" @punctuation)
(VersionNum) @string
(EncName) @string
(Attribute "=" @punctuation)
(AttValue) @string
(AttValue ["\"" "'"] @string)
(Attribute (Name) @attribute)
(STag (Name) @tag)
(ETag (Name) @tag)
(EmptyElemTag (Name) @tag)
[(EntityRef) (CharRef)] @constant.character
(CDSect) @string
(CDSect (CDStart) @string)
(CDStart ["<![" "CDATA" "["] @string)
(CDSect "]]>" @string)
"#;

/// VS Code's Go grammar: `keyword.control.go` for the control words and
/// `keyword.control.import.go` for `import` (#C586C0); the package name is
/// `entity.name.type.package.go`; parameters `variable.parameter.go`; constants
/// `variable.other.constant.go`; interface methods `entity.name.function`.
const GO_EXTRA: &str = r#"["if" "else" "for" "switch" "case" "default" "return" "break" "continue" "goto" "fallthrough" "range" "select" "defer" "go" "import"] @keyword.control
(package_clause (package_identifier) @type)
(parameter_declaration (identifier) @variable.parameter)
(variadic_parameter_declaration (identifier) @variable.parameter)
(const_spec (identifier) @constant)
(method_elem (field_identifier) @function.method)
"#;
/// Appended: the Java query is reversed (`last_pattern_wins`), so these come first. VS Code's
/// Java grammar: control words and `new` are `keyword.control` (#C586C0); modifiers, `class`,
/// `interface`, `enum`, `record`, `extends`, `implements` and `throws` are `storage.modifier`
/// (#569CD6 in both themes); parameters `variable.parameter`; annotation names
/// `storage.type.annotation` (a type) with an uncoloured `@`; `super` `variable.language`;
/// the class after `new` `entity.name.function`; an object before `.field`
/// `variable.other.object`; operators `keyword.operator` (the crate query has none, and `<`
/// `>` of type arguments stay punctuation); package and import paths
/// `storage.modifier.package/import.java`. Primitive types stay the crate's `type.builtin`
/// (`storage.type.primitive.java` is #4EC9B0).
const JAVA_EXTRA: &str = r#"
["if" "else" "for" "while" "do" "switch" "case" "default" "return" "break" "continue" "throw" "try" "catch" "finally" "assert" "yield" "new"] @keyword.control
["public" "private" "protected" "static" "final" "abstract" "synchronized" "transient" "volatile" "native" "strictfp" "class" "interface" "enum" "record" "extends" "implements" "throws"] @keyword.storage.modifier
(formal_parameter name: (identifier) @variable.parameter)
(catch_formal_parameter name: (identifier) @variable.parameter)
(spread_parameter (variable_declarator name: (identifier) @variable.parameter))
(marker_annotation "@" @punctuation)
(annotation "@" @punctuation)
(marker_annotation name: (identifier) @type)
(annotation name: (identifier) @type)
(super) @variable.builtin
(object_creation_expression type: (type_identifier) @function)
(field_access object: (identifier) @variable)
(binary_expression operator: _ @operator)
(assignment_expression operator: _ @operator)
(unary_expression operator: _ @operator)
(update_expression ["++" "--"] @operator)
(variable_declarator "=" @operator)
(scoped_identifier [(identifier) "."] @module.import)
"#;

/// Appended (the C and C++ queries are reversed, so these come first). VS Code's C grammar:
/// control words and preprocessor directives `keyword.control` (#C586C0); `static`, `const`,
/// `extern`, `volatile`, `inline`, `register` `storage.modifier` (#569CD6 in both themes);
/// built-in types `storage.type.built-in.primitive` (#569CD6 / #FF7B72); character and
/// `<…>` include literals strings; `NULL`, `true`, `false` `constant.language`; parameters
/// `variable.parameter`; `->` uncoloured punctuation; a macro's name, object-like or
/// function-like, `entity.name.function.preprocessor` (#569CD6 in both themes). The names in
/// `#ifdef`, `#ifndef`, `#undef` and `defined` are scoped the same way (`#undef` is handled by
/// node because its argument is an opaque `preproc_arg`).
const C_EXTRA: &str = r##"
(preproc_def name: (identifier) @function.preprocessor)
(preproc_ifdef name: (identifier) @function.preprocessor)
(preproc_function_def name: (identifier) @function.preprocessor)
(preproc_defined (identifier) @function.preprocessor)
["if" "else" "for" "while" "do" "switch" "case" "default" "return" "break" "continue" "goto"] @keyword.control
["#include" "#define" "#if" "#ifdef" "#ifndef" "#else" "#elif" "#elifdef" "#elifndef" "#endif" (preproc_directive)] @keyword.control
["static" "const" "extern" "volatile" "inline" "register"] @keyword.storage.modifier
[(primitive_type) (sized_type_specifier)] @keyword.storage.type
[(char_literal) (system_lib_string)] @string
[(null) (true) (false)] @constant.builtin
(escape_sequence) @escape
(parameter_declaration declarator: (identifier) @variable.parameter)
(parameter_declaration declarator: (pointer_declarator declarator: (identifier) @variable.parameter))
(parameter_declaration declarator: (pointer_declarator declarator: (pointer_declarator declarator: (identifier) @variable.parameter)))
(field_expression "->" @punctuation)
"##;
/// Appended after `C_EXTRA`. VS Code's C++ grammar: `try`/`catch`/`throw`, `new`/`delete`
/// (`keyword.operator.new/delete`) and `using` #C586C0; `virtual`, `override`, `constexpr`
/// and a reference `&` `storage.modifier`; namespace names `entity.name.namespace` /
/// `entity.name.scope-resolution` (a type); `auto` a built-in type; the class after `new`
/// a function call.
const CPP_EXTRA: &str = r#"
["try" "catch" "throw" "new" "delete" "using"] @keyword.control
["virtual" "override" "constexpr"] @keyword.storage.modifier
(reference_declarator "&" @keyword.storage.modifier)
(namespace_identifier) @type
(field_declaration_list (access_specifier) . ":" @keyword)
(template_parameter_list ["<" ">"] @punctuation)
(auto) @keyword.storage.type
(new_expression type: (type_identifier) @function)
(parameter_declaration declarator: (reference_declarator (identifier) @variable.parameter))
"#;

/// Appended (the Ruby query is reversed, so these come first, the later ones first of all).
/// VS Code's Ruby grammar: every structural keyword (`class`, `def`, `end`, `do`, …) and the
/// control words are `keyword.control` (#C586C0); `and`/`or`/`not` and the binary operators
/// `keyword.operator`; class, superclass and module names `entity.name.type`; symbols and hash
/// keys `constant.language.symbol` (#569CD6); `#{`/`}` `punctuation.section.embedded`
/// (#569CD6 / #FF7B72) around `meta.embedded` code; regexes `string.regexp`; parameters
/// `variable.parameter.function` / `variable.other.block` (a variable's colours); an assigned
/// local `variable.ruby`; `support.function.kernel` and `keyword.other.special-method` calls.
const RUBY_EXTRA: &str = r##"
["alias" "begin" "break" "case" "class" "def" "do" "else" "elsif" "end" "ensure" "for" "if" "in" "module" "next" "redo" "retry" "rescue" "return" "then" "undef" "unless" "until" "when" "while" "yield" "BEGIN" "END"] @keyword.control
(super) @keyword.control
(binary operator: _ @operator)
(unary operator: _ @operator)
(pair "=>" @punctuation)
(interpolation ["#{" "}"] @keyword)
(interpolation (identifier) @embedded)
[(simple_symbol) (hash_key_symbol) (delimited_symbol) (bare_symbol)] @constant.builtin
(pair key: (hash_key_symbol) ":" @constant.builtin)
(regex) @string.special
(method_parameters (identifier) @variable)
(optional_parameter name: (identifier) @variable)
(keyword_parameter name: (identifier) @variable)
(block_parameters (identifier) @variable)
(assignment left: (identifier) @variable.local)
(operator_assignment left: (identifier) @variable.local)
(call method: (identifier) @function.builtin
 (#any-of? @function.builtin "abort" "at_exit" "autoload" "binding" "callcc" "caller" "caller_locations" "chomp" "chop" "eval" "exec" "exit" "fork" "format" "gets" "global_variables" "gsub" "lambda" "load" "local_variables" "open" "p" "print" "printf" "proc" "putc" "puts" "rand" "readline" "readlines" "select" "set_trace_func" "sleep" "spawn" "sprintf" "srand" "sub" "syscall" "system" "test" "trace_var" "trap" "untrace_var" "warn"))
(call method: (identifier) @keyword
 (#any-of? @keyword "initialize" "new" "loop" "include" "extend" "prepend" "raise" "fail" "attr_reader" "attr_writer" "attr_accessor" "attr" "catch" "throw" "private" "private_class_method" "module_function" "public" "public_class_method" "protected" "refine" "using"))
(class name: (constant) @type)
(class name: (scope_resolution name: (constant) @type))
(superclass (constant) @type)
(module name: (constant) @type)
(module name: (scope_resolution name: (constant) @type))
"##;

fn markdown_injections() -> String {
    // WB: fenced_code_block_* and frontMatter in extensions/markdown-basics/syntaxes/markdown.tmLanguage.json
    "(fenced_code_block (info_string) @injection.info (code_fence_content) @injection.content)\n\
     ((minus_metadata) @injection.content (#set! injection.language \"yaml\"))\n"
        .to_string()
}

fn html_injections() -> String {
    // WB: tags-valid script and style rules in extensions/html/syntaxes/html.tmLanguage.json
    "(script_element (start_tag) @injection.tag (raw_text) @injection.content)\n\
     ((style_element (raw_text) @injection.content) (#set! injection.language \"css\"))\n"
        .to_string()
}

static BUILTIN_LANGUAGES: OnceLock<Vec<Arc<Language>>> = OnceLock::new();

fn builtin_languages() -> &'static [Arc<Language>] {
    BUILTIN_LANGUAGES.get_or_init(|| {
        builtin_configs()
            .into_iter()
            .map(|c| Arc::new(Language::new(c)))
            .collect()
    })
}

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

fn yaml_highlights() -> String {
    format!("{YAML_EXTRA}{}", tree_sitter_yaml::HIGHLIGHTS_QUERY)
}
fn shell_highlights() -> String {
    format!("{SHELL_EXTRA}{}", tree_sitter_bash::HIGHLIGHT_QUERY)
}
fn xml_highlights() -> String {
    format!("{XML_EXTRA}{}", tree_sitter_xml::XML_HIGHLIGHT_QUERY)
}
fn go_highlights() -> String {
    format!("{GO_EXTRA}{}", tree_sitter_go::HIGHLIGHTS_QUERY)
}
fn java_highlights() -> String {
    format!("{}{JAVA_EXTRA}", tree_sitter_java::HIGHLIGHTS_QUERY)
}
fn ruby_highlights() -> String {
    format!("{}{RUBY_EXTRA}", tree_sitter_ruby::HIGHLIGHTS_QUERY)
}
fn c_highlights() -> String {
    format!("{}{C_EXTRA}", tree_sitter_c::HIGHLIGHT_QUERY)
}
fn cpp_highlights() -> String {
    format!(
        "{}{}{C_EXTRA}{CPP_EXTRA}",
        tree_sitter_c::HIGHLIGHT_QUERY,
        tree_sitter_cpp::HIGHLIGHT_QUERY
    )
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
            filename_patterns: &[],
            first_line: None,
            injections: None,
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
            filename_patterns: &[],
            first_line: None,
            injections: None,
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
            filename_patterns: &[],
            first_line: None,
            injections: None,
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
            filename_patterns: &[],
            first_line: None,
            injections: None,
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
            filename_patterns: &[],
            first_line: None,
            injections: None,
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
            filename_patterns: &[],
            first_line: None,
            injections: None,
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
            filename_patterns: &[],
            first_line: None,
            injections: Some(markdown_injections),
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
            filename_patterns: &[],
            first_line: None,
            injections: None,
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
            filename_patterns: &[],
            first_line: None,
            injections: None,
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
            filename_patterns: &[],
            first_line: None,
            injections: Some(html_injections),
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
            filename_patterns: &[],
            first_line: None,
            injections: None,
        },
        // extensions/yaml/package.json, language-configuration.json
        LanguageConfig {
            id: "yaml",
            name: "YAML",
            extensions: &[
                "yaml",
                "yml",
                "eyaml",
                "eyml",
                "cff",
                "yaml-tmlanguage",
                "yaml-tmpreferences",
                "yaml-tmtheme",
                "winget",
            ],
            filenames: &[],
            line_comment: Some("#"),
            grammar: || tree_sitter_yaml::LANGUAGE.into(),
            highlights: yaml_highlights,
            block_comment: None,
            last_pattern_wins: false,
            filename_patterns: &[],
            first_line: Some("^#cloud-config"),
            injections: None,
        },
        // extensions/yaml/package.json: the same grammar and configuration as YAML.
        LanguageConfig {
            id: "dockercompose",
            name: "Compose",
            extensions: &[],
            filenames: &[],
            line_comment: Some("#"),
            grammar: || tree_sitter_yaml::LANGUAGE.into(),
            highlights: yaml_highlights,
            block_comment: None,
            last_pattern_wins: false,
            filename_patterns: &[
                "compose.yml",
                "compose.yaml",
                "compose.*.yml",
                "compose.*.yaml",
                "*docker*compose*.yml",
                "*docker*compose*.yaml",
            ],
            first_line: None,
            injections: None,
        },
        // extensions/shellscript/package.json, language-configuration.json (`.Xsession` is
        // `.xsession` ignoring case).
        LanguageConfig {
            id: "shellscript",
            name: "Shell Script",
            extensions: &[
                "sh",
                "bash",
                "bashrc",
                "bash_aliases",
                "bash_profile",
                "bash_login",
                "ebuild",
                "eclass",
                "profile",
                "bash_logout",
                "xprofile",
                "xsession",
                "xsessionrc",
                "zsh",
                "zshrc",
                "zprofile",
                "zlogin",
                "zlogout",
                "zshenv",
                "zsh-theme",
                "fish",
                "ksh",
                "csh",
                "cshrc",
                "tcshrc",
                "yashrc",
                "yash_profile",
            ],
            filenames: &[
                "APKBUILD",
                "PKGBUILD",
                ".envrc",
                ".hushlogin",
                "zshrc",
                "zshenv",
                "zlogin",
                "zprofile",
                "zlogout",
                "bashrc_Apple_Terminal",
                "zshrc_Apple_Terminal",
            ],
            line_comment: Some("#"),
            grammar: || tree_sitter_bash::LANGUAGE.into(),
            highlights: shell_highlights,
            block_comment: None,
            last_pattern_wins: false,
            filename_patterns: &[],
            first_line: Some(
                r"^#!.*\b(bash|fish|zsh|sh|ksh|dtksh|pdksh|mksh|ash|dash|yash|sh|csh|jcsh|tcsh|itcsh).*|^#\s*-\*-[^*]*mode:\s*shell-script[^*]*-\*-",
            ),
            injections: None,
        },
        // extensions/xml/package.json, xml.language-configuration.json (`xsl` is a separate
        // language, not added). firstLine `(\<\?xml.*)|(\<svg)|(\<\!doctype\s+svg)` with
        // its JS escapes written for `regex`; VS Code prefixes `^`.
        LanguageConfig {
            id: "xml",
            name: "XML",
            extensions: &[
                "xml",
                "xsd",
                "ascx",
                "atom",
                "axml",
                "axaml",
                "bpmn",
                "cpt",
                "csl",
                "csproj",
                "csproj.user",
                "dita",
                "ditamap",
                "dtd",
                "ent",
                "mod",
                "dtml",
                "fsproj",
                "fxml",
                "iml",
                "isml",
                "jmx",
                "launch",
                "menu",
                "mxml",
                "nuspec",
                "opml",
                "owl",
                "proj",
                "props",
                "pt",
                "publishsettings",
                "pubxml",
                "pubxml.user",
                "rbxlx",
                "rbxmx",
                "rdf",
                "rng",
                "rss",
                "shproj",
                "slnx",
                "storyboard",
                "svg",
                "targets",
                "tld",
                "tmx",
                "vbproj",
                "vbproj.user",
                "vcxproj",
                "vcxproj.filters",
                "wixproj",
                "wsdl",
                "wxi",
                "wxl",
                "wxs",
                "xaml",
                "xbl",
                "xib",
                "xlf",
                "xliff",
                "xpdl",
                "xul",
                "xoml",
            ],
            filenames: &[],
            line_comment: None,
            grammar: || tree_sitter_xml::LANGUAGE_XML.into(),
            highlights: xml_highlights,
            block_comment: Some(("<!--", "-->")),
            last_pattern_wins: false,
            filename_patterns: &[],
            first_line: Some(r"(<\?xml.*)|(<svg)|(<!doctype\s+svg)"),
            injections: None,
        },
        // extensions/go/package.json, language-configuration.json
        LanguageConfig {
            id: "go",
            name: "Go",
            extensions: &["go"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_go::LANGUAGE.into(),
            highlights: go_highlights,
            block_comment: Some(("/*", "*/")),
            last_pattern_wins: false,
            filename_patterns: &[],
            first_line: None,
            injections: None,
        },
        // extensions/java/package.json, language-configuration.json. The crate query opens
        // with `(identifier) @variable`, so its later, more specific patterns must win.
        LanguageConfig {
            id: "java",
            name: "Java",
            extensions: &["java", "jav"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_java::LANGUAGE.into(),
            highlights: java_highlights,
            block_comment: Some(("/*", "*/")),
            last_pattern_wins: true,
            filename_patterns: &[],
            first_line: None,
            injections: None,
        },
        // extensions/cpp/package.json (`.h` is C++), language-configuration.json. Both
        // queries open with `(identifier) @variable`, so their later patterns must win.
        LanguageConfig {
            id: "c",
            name: "C",
            extensions: &["c", "i"],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_c::LANGUAGE.into(),
            highlights: c_highlights,
            block_comment: Some(("/*", "*/")),
            last_pattern_wins: true,
            filename_patterns: &[],
            first_line: None,
            injections: None,
        },
        // The C++ query extends the C one, so the C query goes first.
        LanguageConfig {
            id: "cpp",
            name: "C++",
            extensions: &[
                "cpp", "cppm", "cc", "ccm", "cxx", "cxxm", "c++", "c++m", "hpp", "hh", "hxx",
                "h++", "h", "ii", "ino", "inl", "ipp", "ixx", "mpp", "mxx", "tpp", "txx", "hpp.in",
                "h.in",
            ],
            filenames: &[],
            line_comment: Some("//"),
            grammar: || tree_sitter_cpp::LANGUAGE.into(),
            highlights: cpp_highlights,
            block_comment: Some(("/*", "*/")),
            last_pattern_wins: true,
            filename_patterns: &[],
            first_line: None,
            injections: None,
        },
        // extensions/ruby/package.json, language-configuration.json (`.erb` is highlighted as
        // plain Ruby: no injections). The query opens with `(identifier) @variable`.
        LanguageConfig {
            id: "ruby",
            name: "Ruby",
            extensions: &[
                "rb", "rbx", "rjs", "gemspec", "rake", "ru", "erb", "podspec", "rbi",
            ],
            filenames: &[
                "rakefile",
                "gemfile",
                "guardfile",
                "podfile",
                "capfile",
                "cheffile",
                "hobofile",
                "vagrantfile",
                "appraisals",
                "rantfile",
                "berksfile",
                "berksfile.lock",
                "thorfile",
                "puppetfile",
                "dangerfile",
                "brewfile",
                "fastfile",
                "appfile",
                "deliverfile",
                "matchfile",
                "scanfile",
                "snapfile",
                "gymfile",
            ],
            line_comment: Some("#"),
            grammar: || tree_sitter_ruby::LANGUAGE.into(),
            highlights: ruby_highlights,
            block_comment: Some(("=begin", "=end")),
            last_pattern_wins: true,
            filename_patterns: &[],
            first_line: Some(r"^#!\s*/.*\bruby\b"),
            injections: None,
        },
    ]
}
