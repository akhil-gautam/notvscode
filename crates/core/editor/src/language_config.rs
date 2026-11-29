//! Auto-closing and surrounding pairs per language (`editor.autoClosingBrackets` /
//! `editor.autoSurround`: "languageDefined"). Copied from the `language-configuration.json`
//! files VS Code 1.139.1 ships (MIT, see NOTICE.md); languages VS Code has no configuration
//! for use its plain-text one.

/// An `autoClosingPairs` entry. `not_in_*` are its `notIn` token types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoClosingPair {
    pub open: &'static str,
    pub close: &'static str,
    pub not_in_string: bool,
    pub not_in_comment: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct BracketConfig {
    pub auto_closing_pairs: &'static [AutoClosingPair],
    /// Single-char `surroundingPairs` (open, close).
    pub surrounding_pairs: &'static [(char, char)],
    /// The language's `autoCloseBefore`; `None` uses VS Code's defaults.
    pub auto_close_before: Option<&'static str>,
    /// `brackets` (open, close): what VS Code's bracket pair tree matches. (TypeScript's
    /// `colorizedBracketPairs` add only `<>`, which no auto-closing pair opens.)
    pub brackets: &'static [(&'static str, &'static str)],
    /// `colorizedBracketPairs`: the pairs that get a colour. `None` (the key is absent) is
    /// every bracket pair but `<>`; `Some(&[])` colours none (plain text, Markdown). A pair
    /// listed here is a bracket even when `brackets` lacks it.
    pub colorized: Option<&'static [(&'static str, &'static str)]>,
    /// The syntax node kinds whose `<` and `>` children are brackets, for a language whose
    /// `colorized` pairs include `<>`: its grammar marks every other `<` and `>` as an
    /// unbalanced bracket scope.
    pub angle_parents: &'static [&'static str],
    /// `folding.offSide`: blocks are defined by indentation, which decides how the indent
    /// guides run through blank lines.
    pub off_side: bool,
}

/// VS Code `DEFAULT_AUTOCLOSE_BEFORE_LANGUAGE_DEFINED_QUOTES`.
pub const AUTO_CLOSE_BEFORE_QUOTES: &str = ";:.,=}])> \n\t";
/// VS Code `DEFAULT_AUTOCLOSE_BEFORE_LANGUAGE_DEFINED_BRACKETS`.
pub const AUTO_CLOSE_BEFORE_BRACKETS: &str = "'\"`;:.,=}])> \n\t";

impl BracketConfig {
    /// The chars after which a pair opened by `quote` (or a bracket) may auto-close.
    pub fn auto_close_before(&self, quote: bool) -> &'static str {
        self.auto_close_before.unwrap_or(if quote {
            AUTO_CLOSE_BEFORE_QUOTES
        } else {
            AUTO_CLOSE_BEFORE_BRACKETS
        })
    }

    pub fn surround_close(&self, open: char) -> Option<char> {
        self.surrounding_pairs
            .iter()
            .find(|(o, _)| *o == open)
            .map(|(_, c)| *c)
    }

    /// Single-char pairs, for overtype and pair deletion.
    pub fn single_char_pair(&self, open: char, close: char) -> bool {
        self.auto_closing_pairs
            .iter()
            .any(|p| p.open.chars().eq([open]) && p.close.chars().eq([close]))
    }

    /// `open` is one of the language's `brackets` openers.
    pub fn is_bracket_open(&self, open: &str) -> bool {
        self.brackets.iter().any(|(o, _)| *o == open)
    }

    pub fn is_single_char_close(&self, c: char) -> bool {
        self.auto_closing_pairs
            .iter()
            .any(|p| p.close.chars().eq([c]))
    }
}

const fn pair(open: &'static str, close: &'static str) -> AutoClosingPair {
    AutoClosingPair {
        open,
        close,
        not_in_string: false,
        not_in_comment: false,
    }
}
const fn not_in_string(open: &'static str, close: &'static str) -> AutoClosingPair {
    AutoClosingPair {
        not_in_string: true,
        ..pair(open, close)
    }
}
const fn not_in_string_or_comment(open: &'static str, close: &'static str) -> AutoClosingPair {
    AutoClosingPair {
        not_in_string: true,
        not_in_comment: true,
        ..pair(open, close)
    }
}

/// VS Code registers plain text with `brackets` only, so its auto-closing pairs are the
/// brackets, and `surroundingPairs` adds `<>` and the quotes.
pub static PLAIN_TEXT_BRACKETS: BracketConfig = BracketConfig {
    auto_closing_pairs: &[pair("(", ")"), pair("[", "]"), pair("{", "}")],
    surrounding_pairs: &[
        ('{', '}'),
        ('[', ']'),
        ('(', ')'),
        ('<', '>'),
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
    ],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]"), ("(", ")")],
    colorized: Some(&[]),
    angle_parents: &[],
    off_side: true,
};

/// extensions/rust/language-configuration.json
static RUST: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("{", "}"),
        pair("[", "]"),
        pair("(", ")"),
        not_in_string("\"", "\""),
    ],
    surrounding_pairs: &[('{', '}'), ('[', ']'), ('(', ')'), ('"', '"'), ('<', '>')],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]"), ("(", ")")],
    colorized: None,
    angle_parents: &[],
    off_side: false,
};

/// extensions/javascript/javascript-language-configuration.json and
/// extensions/typescript-basics/language-configuration.json (identical pairs).
const JS_TS_BASE: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("${", "}"),
        pair("{", "}"),
        pair("[", "]"),
        pair("(", ")"),
        not_in_string_or_comment("'", "'"),
        not_in_string("\"", "\""),
        not_in_string_or_comment("`", "`"),
        not_in_string("/**", " */"),
    ],
    // `["$", ""]` is left out: an empty closer surrounds nothing.
    surrounding_pairs: &[
        ('{', '}'),
        ('[', ']'),
        ('(', ')'),
        ('\'', '\''),
        ('"', '"'),
        ('`', '`'),
        ('<', '>'),
    ],
    auto_close_before: Some(";:.,=}])>` \n\t"),
    brackets: &[("${", "}"), ("{", "}"), ("[", "]"), ("(", ")")],
    colorized: None,
    angle_parents: &[],
    off_side: false,
};

static JS: BracketConfig = JS_TS_BASE;

/// The TypeScript configuration's `colorizedBracketPairs` add `<>`. Its grammar's
/// `unbalancedBracketScopes` leave only the type arguments and parameters as brackets.
static TS: BracketConfig = BracketConfig {
    colorized: Some(&[("(", ")"), ("[", "]"), ("{", "}"), ("<", ">")]),
    angle_parents: &["type_arguments", "type_parameters"],
    ..JS_TS_BASE
};

/// extensions/json/language-configuration.json (no `surroundingPairs`, so the auto-closing
/// pairs surround).
static JSON: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        not_in_string("{", "}"),
        not_in_string("[", "]"),
        not_in_string("(", ")"),
        not_in_string("'", "'"),
        not_in_string_or_comment("\"", "\""),
        not_in_string_or_comment("`", "`"),
    ],
    surrounding_pairs: &[
        ('{', '}'),
        ('[', ']'),
        ('(', ')'),
        ('\'', '\''),
        ('"', '"'),
        ('`', '`'),
    ],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]")],
    colorized: None,
    angle_parents: &[],
    off_side: false,
};

/// extensions/markdown-basics/language-configuration.json
static MARKDOWN: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("{", "}"),
        pair("[", "]"),
        pair("(", ")"),
        not_in_string("<", ">"),
    ],
    surrounding_pairs: &[
        ('(', ')'),
        ('[', ']'),
        ('`', '`'),
        ('_', '_'),
        ('*', '*'),
        ('{', '}'),
        ('\'', '\''),
        ('"', '"'),
        ('<', '>'),
        ('~', '~'),
        ('$', '$'),
    ],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]"), ("(", ")")],
    colorized: Some(&[]),
    angle_parents: &[],
    off_side: true,
};

/// extensions/python/language-configuration.json
static PYTHON: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("{", "}"),
        pair("[", "]"),
        pair("(", ")"),
        not_in_string("\"", "\""),
        not_in_string_or_comment("r\"", "\""),
        not_in_string_or_comment("R\"", "\""),
        not_in_string_or_comment("u\"", "\""),
        not_in_string_or_comment("U\"", "\""),
        not_in_string_or_comment("f\"", "\""),
        not_in_string_or_comment("F\"", "\""),
        not_in_string_or_comment("b\"", "\""),
        not_in_string_or_comment("B\"", "\""),
        not_in_string_or_comment("'", "'"),
        not_in_string_or_comment("r'", "'"),
        not_in_string_or_comment("R'", "'"),
        not_in_string_or_comment("u'", "'"),
        not_in_string_or_comment("U'", "'"),
        not_in_string_or_comment("f'", "'"),
        not_in_string_or_comment("F'", "'"),
        not_in_string_or_comment("b'", "'"),
        not_in_string_or_comment("B'", "'"),
        not_in_string("`", "`"),
    ],
    surrounding_pairs: &[
        ('{', '}'),
        ('[', ']'),
        ('(', ')'),
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
    ],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]"), ("(", ")")],
    colorized: None,
    angle_parents: &[],
    off_side: true,
};

/// extensions/html/language-configuration.json (plain quotes; `<!--` is not in strings or
/// comments; `colorizedBracketPairs: []`).
static HTML: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("{", "}"),
        pair("[", "]"),
        pair("(", ")"),
        pair("'", "'"),
        pair("\"", "\""),
        not_in_string_or_comment("<!--", "-->"),
    ],
    surrounding_pairs: &[
        ('\'', '\''),
        ('"', '"'),
        ('{', '}'),
        ('[', ']'),
        ('(', ')'),
        ('<', '>'),
    ],
    auto_close_before: None,
    brackets: &[("<!--", "-->"), ("{", "}"), ("(", ")")],
    colorized: Some(&[]),
    angle_parents: &[],
    off_side: false,
};

/// extensions/css/language-configuration.json (every pair `notIn` string and comment).
static CSS: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        not_in_string_or_comment("{", "}"),
        not_in_string_or_comment("[", "]"),
        not_in_string_or_comment("(", ")"),
        not_in_string_or_comment("\"", "\""),
        not_in_string_or_comment("'", "'"),
    ],
    surrounding_pairs: &[('{', '}'), ('[', ']'), ('(', ')'), ('"', '"'), ('\'', '\'')],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]"), ("(", ")")],
    colorized: None,
    angle_parents: &[],
    off_side: false,
};

/// extensions/yaml/language-configuration.json (every pair plain; `folding.offSide`). The
/// `dockercompose` language uses the same file.
static YAML: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("{", "}"),
        pair("[", "]"),
        pair("(", ")"),
        pair("\"", "\""),
        pair("'", "'"),
    ],
    surrounding_pairs: &[('{', '}'), ('[', ']'), ('(', ')'), ('"', '"'), ('\'', '\'')],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]"), ("(", ")")],
    colorized: None,
    angle_parents: &[],
    off_side: true,
};

/// extensions/shellscript/language-configuration.json (the three quotes are `notIn` string).
static SHELL: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("{", "}"),
        pair("[", "]"),
        pair("(", ")"),
        not_in_string("\"", "\""),
        not_in_string("'", "'"),
        not_in_string("`", "`"),
    ],
    surrounding_pairs: &[
        ('{', '}'),
        ('[', ']'),
        ('(', ')'),
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
    ],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]"), ("(", ")")],
    colorized: None,
    angle_parents: &[],
    off_side: false,
};

/// extensions/xml/xml.language-configuration.json (`colorizedBracketPairs: []`). Deviation:
/// only a start tag's `<` and `>` are an angle pair. VS Code pairs every `<`…`>` outside
/// strings and comments, but tree-sitter-xml lexes an end tag's `</` and an empty element's
/// `/>` as single tokens.
static XML: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("{", "}"),
        pair("[", "]"),
        pair("(", ")"),
        not_in_string("\"", "\""),
        not_in_string("'", "'"),
        not_in_string_or_comment("<!--", "-->"),
    ],
    surrounding_pairs: &[
        ('\'', '\''),
        ('"', '"'),
        ('{', '}'),
        ('[', ']'),
        ('(', ')'),
        ('<', '>'),
    ],
    auto_close_before: None,
    brackets: &[("<!--", "-->"), ("<", ">"), ("{", "}"), ("(", ")")],
    colorized: Some(&[]),
    angle_parents: &["STag"],
    off_side: false,
};

/// extensions/go/language-configuration.json (`` ` `` and `"` `notIn` string, `'` `notIn`
/// string and comment).
static GO: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("{", "}"),
        pair("[", "]"),
        pair("(", ")"),
        not_in_string("`", "`"),
        not_in_string("\"", "\""),
        not_in_string_or_comment("'", "'"),
    ],
    surrounding_pairs: &[
        ('{', '}'),
        ('[', ']'),
        ('(', ')'),
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
    ],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]"), ("(", ")")],
    colorized: None,
    angle_parents: &[],
    off_side: false,
};

/// extensions/java/language-configuration.json (the quotes and `/**` → ` */` `notIn` string;
/// `<>` surrounds).
static JAVA: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("{", "}"),
        pair("[", "]"),
        pair("(", ")"),
        not_in_string("\"", "\""),
        not_in_string("'", "'"),
        not_in_string("/**", " */"),
    ],
    surrounding_pairs: &[
        ('{', '}'),
        ('[', ']'),
        ('(', ')'),
        ('"', '"'),
        ('\'', '\''),
        ('<', '>'),
    ],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]"), ("(", ")")],
    colorized: None,
    angle_parents: &[],
    off_side: false,
};

/// extensions/cpp/language-configuration.json, shared by `c` and `cpp` (pairs in the bundle's
/// order; `<>` surrounds).
static C_CPP: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("[", "]"),
        pair("{", "}"),
        pair("(", ")"),
        not_in_string_or_comment("'", "'"),
        not_in_string("\"", "\""),
        not_in_string_or_comment("/*", "*/"),
        not_in_string("/**", " */"),
    ],
    surrounding_pairs: &[
        ('{', '}'),
        ('[', ']'),
        ('(', ')'),
        ('"', '"'),
        ('\'', '\''),
        ('<', '>'),
    ],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]"), ("(", ")")],
    colorized: None,
    angle_parents: &[],
    off_side: false,
};

/// extensions/ruby/language-configuration.json (the three quotes `notIn` string).
static RUBY: BracketConfig = BracketConfig {
    auto_closing_pairs: &[
        pair("{", "}"),
        pair("[", "]"),
        pair("(", ")"),
        not_in_string("\"", "\""),
        not_in_string("'", "'"),
        not_in_string("`", "`"),
    ],
    surrounding_pairs: &[
        ('{', '}'),
        ('[', ']'),
        ('(', ')'),
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
    ],
    auto_close_before: None,
    brackets: &[("{", "}"), ("[", "]"), ("(", ")")],
    colorized: None,
    angle_parents: &[],
    off_side: false,
};

/// The configuration for a VS Code language id. TOML has none in VS Code 1.139.1 (no built-in
/// extension), so it gets plain text's.
pub fn bracket_config(language_id: &str) -> &'static BracketConfig {
    match language_id {
        "rust" => &RUST,
        "javascript" | "javascriptreact" => &JS,
        "typescript" | "typescriptreact" => &TS,
        "json" => &JSON,
        "markdown" => &MARKDOWN,
        "python" => &PYTHON,
        "html" => &HTML,
        "css" => &CSS,
        "yaml" | "dockercompose" => &YAML,
        "shellscript" => &SHELL,
        "xml" => &XML,
        "go" => &GO,
        "java" => &JAVA,
        "c" | "cpp" => &C_CPP,
        "ruby" => &RUBY,
        _ => &PLAIN_TEXT_BRACKETS,
    }
}
