//! Per-language `indentationRules` and `onEnterRules` copied verbatim from VS Code 1.143.0's
//! built-in extension `language-configuration.json` files (MIT, see NOTICE.md) plus the
//! TypeScript/JavaScript extension's `javascript.ts` / `typescript.ts` rules.
//!
//! Pre-audit T21-06: `jsonc` shares `json`'s config and `dockercompose` shares `yaml`'s config.
//! Pre-audit T21-08: Ruby's `increaseIndentPattern` removes the miscounted `\4` backreference
//! (documented inline below).
use crate::indent_rules::{EnterRule, IndentAction, IndentConfig, IndentPatterns};

const LINE_COMMENT_ON_ENTER: EnterRule = EnterRule {
    before_text: Some(r"^\s*//\s*\S|\s//\s+\S"),
    after_text: Some(r"^(?!\s*$)"),
    previous_line_text: None,
    ignore_case: false,
    indent: IndentAction::None,
    append_text: Some("// "),
    remove_text: 0,
};

static EMPTY: IndentConfig = IndentConfig::new(None, &[]);

// ---- Rust (extensions/rust/language-configuration.json) -----------------------------------

static RUST_ON_ENTER: [EnterRule; 1] = [LINE_COMMENT_ON_ENTER];
static RUST: IndentConfig = IndentConfig::new(
    Some(IndentPatterns {
        increase: Some(r#"^.*\{[^}"']*$|^.*\([^)"']*$"#),
        decrease: Some(r"^\s*(\s*\/[*].*[*]\/\s*)*[})]"),
        indent_next_line: None,
        unindented_line: None,
    }),
    &RUST_ON_ENTER,
);

// ---- JavaScript / TypeScript (extensions/javascript + typescript-language-features) -------
// Verified identical between javascript and typescript in VS Code 1.143.0.

static JS_TS_ON_ENTER: [EnterRule; 11] = [
    EnterRule {
        before_text: Some(r"^\s*/\*\*(?!/)([^\*]|\*(?!/))*$"),
        after_text: Some(r"^\s*\*/$"),
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::IndentOutdent,
        append_text: Some(" * "),
        remove_text: 0,
    },
    EnterRule {
        before_text: Some(r"^\s*/\*\*(?!/)([^\*]|\*(?!/))*$"),
        after_text: None,
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::None,
        append_text: Some(" * "),
        remove_text: 0,
    },
    EnterRule {
        before_text: Some(r"^(\t|[ ])*\*([ ]([^\*]|\*(?!/))*)?$"),
        after_text: None,
        previous_line_text: Some(r"(?=^(\s*(/\*\*|\*)).*)(?=(?!(\s*\*/)))"),
        ignore_case: false,
        indent: IndentAction::None,
        append_text: Some("* "),
        remove_text: 0,
    },
    EnterRule {
        before_text: Some(r"^(\t|[ ])*[ ]\*/\s*$"),
        after_text: None,
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::None,
        append_text: None,
        remove_text: 1,
    },
    EnterRule {
        before_text: Some(r"^(\t|[ ])*[ ]\*[^/]*\*/\s*$"),
        after_text: None,
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::None,
        append_text: None,
        remove_text: 1,
    },
    EnterRule {
        before_text: Some(r"^\s*(\bcase\s.+:|\bdefault:)$"),
        after_text: Some(r"^(?!\s*(\bcase\b|\bdefault\b))"),
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::Indent,
        append_text: None,
        remove_text: 0,
    },
    EnterRule {
        before_text: Some(r"^\s+([^{i\s]|i(?!f\b))"),
        after_text: None,
        previous_line_text: Some(r"^\s*(((else ?)?if|for|while)\s*\(.*\)\s*|else\s*)$"),
        ignore_case: false,
        indent: IndentAction::Outdent,
        append_text: None,
        remove_text: 0,
    },
    EnterRule {
        before_text: Some(r"^.*\([^\)]*$"),
        after_text: Some(r"^\s*\).*$"),
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::IndentOutdent,
        append_text: Some("\t"),
        remove_text: 0,
    },
    EnterRule {
        before_text: Some(r"^.*\{[^\}]*$"),
        after_text: Some(r"^\s*\}.*$"),
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::IndentOutdent,
        append_text: Some("\t"),
        remove_text: 0,
    },
    EnterRule {
        before_text: Some(r"^.*\[[^\]]*$"),
        after_text: Some(r"^\s*\].*$"),
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::IndentOutdent,
        append_text: Some("\t"),
        remove_text: 0,
    },
    LINE_COMMENT_ON_ENTER,
];

static JS_TS: IndentConfig = IndentConfig::new(
    Some(IndentPatterns {
        increase: Some(r"^.*(\{[^}]*|\([^)]*|\[[^\]]*)$"),
        decrease: Some(r"^\s*[\}\]\)].*$"),
        indent_next_line: Some(
            r"^((.*=>\s*)|((.*[^\w]+|\s*)((if|while|for)\s*\(.*\)\s*|else\s*)))$",
        ),
        unindented_line: Some(
            r"^(\t|[ ])*[ ]\*[^/]*\*/\s*$|^(\t|[ ])*[ ]\*/\s*$|^(\t|[ ])*\*([ ]([^\*]|\*(?!/))*)?$",
        ),
    }),
    &JS_TS_ON_ENTER,
);

// ---- JSON / JSONC (extensions/json/language-configuration.json) ---------------------------

static JSON_ON_ENTER: [EnterRule; 1] = [LINE_COMMENT_ON_ENTER];
static JSON: IndentConfig = IndentConfig::new(
    Some(IndentPatterns {
        increase: Some(
            r#"({+(?=((\\.|[^"\\])*"(\\.|[^"\\])*")*[^"}]*)$)|(\[+(?=((\\.|[^"\\])*"(\\.|[^"\\])*")*[^"\]]*)$)"#,
        ),
        decrease: Some(r"^\s*[}\]],?\s*$"),
        indent_next_line: None,
        unindented_line: None,
    }),
    &JSON_ON_ENTER,
);

// ---- Python (extensions/python/language-configuration.json) -------------------------------

static PYTHON_ON_ENTER: [EnterRule; 1] = [EnterRule {
    before_text: Some(
        r"^\s*(?:def|class|for|if|elif|else|while|try|with|finally|except|async).*?:\s*$",
    ),
    after_text: None,
    previous_line_text: None,
    ignore_case: false,
    indent: IndentAction::Indent,
    append_text: None,
    remove_text: 0,
}];

static PYTHON: IndentConfig = IndentConfig::new(None, &PYTHON_ON_ENTER);

// ---- HTML (extensions/html/language-configuration.json) -----------------------------------

static HTML_ON_ENTER: [EnterRule; 2] = [
    EnterRule {
        before_text: Some(
            r#"<(?!(?:area|base|br|col|embed|hr|img|input|keygen|link|menuitem|meta|param|source|track|wbr))([_:\w][_:\w-.\d]*)(?:(?:[^'"/>]|"[^"]*"|'[^']*')*?(?!\/)>)[^<]*$"#,
        ),
        after_text: Some(r"^<\/([_:\w][_:\w-.\d]*)\s*>"),
        previous_line_text: None,
        ignore_case: true,
        indent: IndentAction::IndentOutdent,
        append_text: None,
        remove_text: 0,
    },
    EnterRule {
        before_text: Some(
            r#"<(?!(?:area|base|br|col|embed|hr|img|input|keygen|link|menuitem|meta|param|source|track|wbr))([_:\w][_:\w-.\d]*)(?:(?:[^'"/>]|"[^"]*"|'[^']*')*?(?!\/)>)[^<]*$"#,
        ),
        after_text: None,
        previous_line_text: None,
        ignore_case: true,
        indent: IndentAction::Indent,
        append_text: None,
        remove_text: 0,
    },
];

static HTML: IndentConfig = IndentConfig::new(
    Some(IndentPatterns {
        increase: Some(
            r#"<(?!\?|(?:area|base|br|col|frame|hr|html|img|input|keygen|link|menuitem|meta|param|source|track|wbr)\b|[^>]*\/>)([-_\.A-Za-z0-9]+)(?=\s|>)\b[^>]*>(?!.*<\/\1>)|<!--(?!.*-->)|\{[^}"']*$"#,
        ),
        decrease: Some(r"^\s*(<\/(?!html)[-_\.A-Za-z0-9]+\b[^>]*>|-->|\})"),
        indent_next_line: None,
        unindented_line: None,
    }),
    &HTML_ON_ENTER,
);

// ---- CSS (extensions/css/language-configuration.json) -------------------------------------

static CSS: IndentConfig = IndentConfig::new(
    Some(IndentPatterns {
        increase: Some(r"(^.*\{[^}]*$)"),
        decrease: Some(r"^\s*\}"),
        indent_next_line: None,
        unindented_line: None,
    }),
    &[],
);

// ---- YAML / dockercompose (extensions/yaml/language-configuration.json) -------------------

static YAML: IndentConfig = IndentConfig::new(
    Some(IndentPatterns {
        increase: Some(r#"^\s*.*(:|-) ?(&amp;\w+)?(\{[^}"']*|\([^)"']*)?$"#),
        decrease: Some(r"^\s+\}$"),
        indent_next_line: None,
        unindented_line: None,
    }),
    &[],
);

// ---- Go (extensions/go/language-configuration.json) ---------------------------------------

static GO_ON_ENTER: [EnterRule; 1] = [LINE_COMMENT_ON_ENTER];
static GO: IndentConfig = IndentConfig::new(
    Some(IndentPatterns {
        increase: Some(
            r#"^.*(\bcase\b.*:|\bdefault\b:|(\b(func|if|else|switch|select|for|struct)\b.*)?{[^}"'`]*|\([^)"'`]*)$"#,
        ),
        decrease: Some(r"^\s*(\bcase\b.*:|\bdefault\b:|}[)}]*[),]?|\)[,]?)$"),
        indent_next_line: None,
        unindented_line: None,
    }),
    &GO_ON_ENTER,
);

// ---- C / C++ (extensions/cpp/language-configuration.json) ---------------------------------

static CPP_ON_ENTER: [EnterRule; 2] = [
    EnterRule {
        before_text: Some(r"^\s+([^{i\s]|i(?!f\b))"),
        after_text: None,
        previous_line_text: Some(r"^\s*(((else ?)?if|for|while)\s*\(.*\)\s*|else\s*)$"),
        ignore_case: false,
        indent: IndentAction::Outdent,
        append_text: None,
        remove_text: 0,
    },
    LINE_COMMENT_ON_ENTER,
];

static CPP: IndentConfig = IndentConfig::new(
    Some(IndentPatterns {
        increase: Some(r"^.*(\{[^}]*|\([^)]*|\[[^\]]*)$"),
        decrease: Some(r"^\s*[\}\]\)].*$"),
        indent_next_line: None,
        unindented_line: None,
    }),
    &CPP_ON_ENTER,
);

// ---- Java (extensions/java/language-configuration.json) -----------------------------------

static JAVA_ON_ENTER: [EnterRule; 7] = [
    EnterRule {
        before_text: Some(r"^\s*/\*\*(?!/)([^\*]|\*(?!/))*$"),
        after_text: Some(r"^\s*\*/$"),
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::IndentOutdent,
        append_text: Some(" * "),
        remove_text: 0,
    },
    EnterRule {
        before_text: Some(r"^\s*/\*\*(?!/)([^\*]|\*(?!/))*$"),
        after_text: None,
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::None,
        append_text: Some(" * "),
        remove_text: 0,
    },
    EnterRule {
        before_text: Some(r"^(\t|[ ])*[ ]\*([ ]([^\*]|\*(?!/))*)?$"),
        after_text: None,
        previous_line_text: Some(r"(?=^(\s*(/\*\*|\*)).*)(?=(?!(\s*\*/)))"),
        ignore_case: false,
        indent: IndentAction::None,
        append_text: Some("* "),
        remove_text: 0,
    },
    EnterRule {
        before_text: Some(r"^(\t|[ ])*[ ]\*/\s*$"),
        after_text: None,
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::None,
        append_text: None,
        remove_text: 1,
    },
    EnterRule {
        before_text: Some(r"^(\t|[ ])*[ ]\*[^/]*\*/\s*$"),
        after_text: None,
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::None,
        append_text: None,
        remove_text: 1,
    },
    EnterRule {
        before_text: Some(r"^\s*(\bcase\s.+:|\bdefault:)$"),
        after_text: Some(r"^(?!\s*(\bcase\b|\bdefault\b))"),
        previous_line_text: None,
        ignore_case: false,
        indent: IndentAction::Indent,
        append_text: None,
        remove_text: 0,
    },
    LINE_COMMENT_ON_ENTER,
];

static JAVA: IndentConfig = IndentConfig::new(None, &JAVA_ON_ENTER);

// ---- Ruby (extensions/ruby/language-configuration.json) -----------------------------------

static RUBY: IndentConfig = IndentConfig::new(
    Some(IndentPatterns {
        // Pre-audit T21-08: VS Code's Ruby pattern ends with `("|'|/).*\4`, where capture
        // group 4 is `([^#]*\sdo\b)` (the grammar author miscounted the quote group). In JS
        // an unmatched backreference matches the empty string, whereas in `fancy-regex` it
        // fails the branch. Removing `\4` matches JS on every non-`do` line (such as
        // `if x == "a;b"`), and only diverges on `do` lines that contain a quoted `#`, `{`,
        // or `;` after `do` (e.g. `items.each do |x| puts "a;b"` returns 1 here vs 0 in JS).
        increase: Some(
            r#"^\s*((begin|class|(private|protected)\s+def|def|else|elsif|ensure|for|if|module|rescue|unless|until|when|in|while|case)|([^#]*\sdo\b)|([^#]*=\s*(case|if|unless)))\b([^#\{;]|("|'|/).*)*(#.*)?$"#,
        ),
        decrease: Some(
            r"^\s*([}\]]([,)]?\s*(#|$)|\.[a-zA-Z_]\w*\b)|(end|rescue|ensure|else|elsif)\b|(in|when)\s)",
        ),
        indent_next_line: None,
        unindented_line: None,
    }),
    &[],
);

pub(crate) fn indent_config(language_id: &str) -> &'static IndentConfig {
    match language_id {
        "rust" => &RUST,
        "javascript" | "javascriptreact" | "typescript" | "typescriptreact" => &JS_TS,
        "json" | "jsonc" => &JSON,
        "python" => &PYTHON,
        "html" => &HTML,
        "css" => &CSS,
        "yaml" | "dockercompose" => &YAML,
        "go" => &GO,
        "c" | "cpp" => &CPP,
        "java" => &JAVA,
        "ruby" => &RUBY,
        _ => &EMPTY,
    }
}
