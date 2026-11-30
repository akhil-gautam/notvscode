//! Language indentation rules, `onEnterRules`, JS-to-Rust pattern translation, and the shared
//! per-command regex budget (R5).
use nv_regex::{Budget, SearchRegex};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// `editor.autoIndent` (WB 1.143.0 option 16 `autoIndent` at 459952, default `"full"`).
/// Variant order matches VS Code's `EditorAutoIndentStrategy` (0..=4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AutoIndent {
    None,
    Keep,
    Brackets,
    Advanced,
    #[default]
    Full,
}

impl AutoIndent {
    pub fn level(self) -> u8 {
        match self {
            AutoIndent::None => 0,
            AutoIndent::Keep => 1,
            AutoIndent::Brackets => 2,
            AutoIndent::Advanced => 3,
            AutoIndent::Full => 4,
        }
    }

    pub fn from_setting(s: &str) -> Option<Self> {
        match s {
            "none" => Some(AutoIndent::None),
            "keep" => Some(AutoIndent::Keep),
            "brackets" => Some(AutoIndent::Brackets),
            "advanced" => Some(AutoIndent::Advanced),
            "full" => Some(AutoIndent::Full),
            _ => None,
        }
    }
}

/// `IndentAction` of a language configuration (WB: 0 None, 1 Indent, 2 IndentOutdent, 3 Outdent).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndentAction {
    None,
    Indent,
    IndentOutdent,
    Outdent,
}

/// Bit flags returned by [`IndentConfig::metadata`] (VS Code `IndentConsts`).
pub const INCREASE_MASK: u8 = 1;
pub const DECREASE_MASK: u8 = 2;
pub const INDENT_NEXTLINE_MASK: u8 = 4;
pub const UNINDENT_MASK: u8 = 8;

/// Declared performance deviation (pre-audit T21-12): lines longer than this skip indentation
/// rules (VS Code has no per-line cap here; a minified line would otherwise pay quadratic regex
/// work).
pub const MAX_INDENT_LINE: usize = 20_000;

/// Upper bound on non-empty regex-evaluated lines visited by the meaningful-line scan
/// (pre-audit T21-13: empty-line runs are skipped for free before touching this counter).
pub const MAX_INDENT_SCAN_LINES: usize = 1_000;

/// One command's total regex evaluation budget across all cursors and scanned lines (R5).
pub const INDENT_COMMAND_BUDGET: Duration = Duration::from_millis(20);

/// Shared regex budget for a single editor command (Enter, type, paste, insertLine*).
/// Once exhausted, further indentation regexes return `false` so multi-cursor commands on
/// adversarial input stay bounded in total wall-clock time (R5).
pub struct IndentBudget {
    regex: Budget,
    deadline: Instant,
    exhausted: bool,
}

impl IndentBudget {
    pub fn new() -> Self {
        Self::with_duration(INDENT_COMMAND_BUDGET)
    }

    pub fn with_duration(time: Duration) -> Self {
        Self {
            regex: Budget::new(time),
            deadline: Instant::now() + time,
            exhausted: false,
        }
    }

    pub fn is_exhausted(&mut self) -> bool {
        if !self.exhausted && (self.regex.is_exhausted() || Instant::now() >= self.deadline) {
            self.exhausted = true;
        }
        self.exhausted
    }

    /// True only if a backtracking (`Fancy`) regex evaluation has already exhausted this budget.
    pub fn was_exhausted(&self) -> bool {
        self.exhausted || self.regex.is_exhausted()
    }
}

impl Default for IndentBudget {
    fn default() -> Self {
        Self::new()
    }
}

pub struct EnterRule {
    pub before_text: Option<&'static str>,
    pub after_text: Option<&'static str>,
    pub previous_line_text: Option<&'static str>,
    pub ignore_case: bool,
    pub indent: IndentAction,
    pub append_text: Option<&'static str>,
    pub remove_text: usize,
}

pub struct IndentPatterns {
    pub increase: Option<&'static str>,
    pub decrease: Option<&'static str>,
    pub indent_next_line: Option<&'static str>,
    pub unindented_line: Option<&'static str>,
}

/// Result of a matching `onEnter` rule (before `getEnterAction` post-processing).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchedEnterRule {
    pub indent: IndentAction,
    pub append_text: Option<&'static str>,
    pub remove_text: usize,
}

struct CompiledEnterRule {
    before_text: Option<Option<SearchRegex>>,
    after_text: Option<Option<SearchRegex>>,
    previous_line_text: Option<Option<SearchRegex>>,
    action: MatchedEnterRule,
}

struct CompiledConfig {
    increase: Option<SearchRegex>,
    decrease: Option<SearchRegex>,
    indent_next_line: Option<SearchRegex>,
    unindented_line: Option<SearchRegex>,
    on_enter: Vec<CompiledEnterRule>,
    uncompilable: usize,
}

pub struct IndentConfig {
    patterns: Option<IndentPatterns>,
    on_enter: &'static [EnterRule],
    compiled: OnceLock<CompiledConfig>,
}

fn compile_js(src: &str, ignore_case: bool, uncompilable: &mut usize) -> Option<SearchRegex> {
    let translated = js_pattern_to_rust(src);
    match SearchRegex::new(&translated, ignore_case) {
        Ok(re) => Some(re),
        Err(_) => {
            *uncompilable += 1;
            None
        }
    }
}

fn matches_opt(re: Option<&SearchRegex>, line: &str, budget: &mut IndentBudget) -> bool {
    let Some(re) = re else {
        return false;
    };
    if line.len() > MAX_INDENT_LINE {
        return false;
    }
    // Linear-time `Plain` regexes never backtrack; only `Fancy` (backtracking) regexes draw
    // from and enforce the shared 20 ms command budget (R5).
    if re.is_fancy() && budget.is_exhausted() {
        return false;
    }
    let hit = re.find_at(line, 0, &mut budget.regex).is_some();
    if budget.regex.is_exhausted() {
        budget.exhausted = true;
    }
    hit
}

impl IndentConfig {
    pub const fn new(patterns: Option<IndentPatterns>, on_enter: &'static [EnterRule]) -> Self {
        Self {
            patterns,
            on_enter,
            compiled: OnceLock::new(),
        }
    }

    fn compiled(&self) -> &CompiledConfig {
        self.compiled.get_or_init(|| {
            let mut uncompilable = 0;
            let (increase, decrease, indent_next_line, unindented_line) = match &self.patterns {
                Some(p) => (
                    p.increase
                        .and_then(|s| compile_js(s, false, &mut uncompilable)),
                    p.decrease
                        .and_then(|s| compile_js(s, false, &mut uncompilable)),
                    p.indent_next_line
                        .and_then(|s| compile_js(s, false, &mut uncompilable)),
                    p.unindented_line
                        .and_then(|s| compile_js(s, false, &mut uncompilable)),
                ),
                None => (None, None, None, None),
            };
            let on_enter = self
                .on_enter
                .iter()
                .map(|r| CompiledEnterRule {
                    before_text: r
                        .before_text
                        .map(|s| compile_js(s, r.ignore_case, &mut uncompilable)),
                    after_text: r
                        .after_text
                        .map(|s| compile_js(s, r.ignore_case, &mut uncompilable)),
                    previous_line_text: r
                        .previous_line_text
                        .map(|s| compile_js(s, r.ignore_case, &mut uncompilable)),
                    action: MatchedEnterRule {
                        indent: r.indent,
                        append_text: r.append_text,
                        remove_text: r.remove_text,
                    },
                })
                .collect();
            CompiledConfig {
                increase,
                decrease,
                indent_next_line,
                unindented_line,
                on_enter,
                uncompilable,
            }
        })
    }

    /// Number of patterns in this configuration that failed to compile.
    pub fn uncompilable(&self) -> usize {
        self.compiled().uncompilable
    }

    /// Ensure the language's patterns are compiled (one-time `OnceLock` init) so compilation
    /// time is never charged against a command's execution [`IndentBudget`].
    pub(crate) fn ensure_compiled(&self) {
        let _ = self.compiled();
    }

    /// Indentation metadata bitmask for `line` (VS Code `IndentRulesSupport.getIndentMetadata`).
    pub fn metadata(&self, line: &str) -> u8 {
        self.ensure_compiled();
        let mut budget = IndentBudget::new();
        self.metadata_with_budget(line, &mut budget)
    }

    pub(crate) fn metadata_with_budget(&self, line: &str, budget: &mut IndentBudget) -> u8 {
        if self.patterns.is_none() || line.len() > MAX_INDENT_LINE {
            return 0;
        }
        let c = self.compiled();
        let mut ret = 0u8;
        if matches_opt(c.increase.as_ref(), line, budget) {
            ret |= INCREASE_MASK;
        }
        if matches_opt(c.decrease.as_ref(), line, budget) {
            ret |= DECREASE_MASK;
        }
        if matches_opt(c.indent_next_line.as_ref(), line, budget) {
            ret |= INDENT_NEXTLINE_MASK;
        }
        if matches_opt(c.unindented_line.as_ref(), line, budget) {
            ret |= UNINDENT_MASK;
        }
        ret
    }

    pub(crate) fn should_increase(&self, line: &str, budget: &mut IndentBudget) -> bool {
        matches_opt(self.compiled().increase.as_ref(), line, budget)
    }

    pub(crate) fn should_decrease(&self, line: &str, budget: &mut IndentBudget) -> bool {
        matches_opt(self.compiled().decrease.as_ref(), line, budget)
    }

    pub(crate) fn should_indent_next_line(&self, line: &str, budget: &mut IndentBudget) -> bool {
        matches_opt(self.compiled().indent_next_line.as_ref(), line, budget)
    }

    pub(crate) fn should_ignore(&self, line: &str, budget: &mut IndentBudget) -> bool {
        matches_opt(self.compiled().unindented_line.as_ref(), line, budget)
    }

    /// Match the language's `onEnterRules` (WB 1.143.0 `onEnter` at 547240).
    pub(crate) fn match_on_enter(
        &self,
        previous_line: &str,
        before: &str,
        after: &str,
        budget: &mut IndentBudget,
    ) -> Option<MatchedEnterRule> {
        let c = self.compiled();
        for rule in &c.on_enter {
            let check = |pat: &Option<Option<SearchRegex>>, text: &str, b: &mut IndentBudget| {
                match pat {
                    None => true,
                    Some(None) => false, // uncompilable pattern never matches
                    Some(Some(re)) => matches_opt(Some(re), text, b),
                }
            };
            if check(&rule.before_text, before, budget)
                && check(&rule.after_text, after, budget)
                && check(&rule.previous_line_text, previous_line, budget)
            {
                return Some(rule.action);
            }
        }
        None
    }

    pub fn has_patterns(&self) -> bool {
        self.patterns.is_some()
    }

    #[doc(hidden)]
    pub fn on_enter_len(&self) -> usize {
        self.on_enter.len()
    }
}

/// Indentation and `onEnter` configuration for `language_id`.
pub fn indent_config(language_id: &str) -> &'static IndentConfig {
    crate::indent_config::indent_config(language_id)
}

/// Indentation metadata bitmask for `line` under `language_id`.
pub fn indent_metadata(language_id: &str, line: &str) -> u8 {
    indent_config(language_id).metadata(line)
}

/// Translate a JavaScript (Annex B / non-`u`) regular expression source into syntax accepted by
/// Rust `regex` / `fancy-regex`:
/// - `[]` -> `[^\s\S]` (matches nothing), `[^]` -> `[\s\S]` (matches any char including newline)
/// - Inside `[...]`, escape `-` adjacent to a shorthand class (`\w`, `\d`, `\s`, `\W`, `\D`, `\S`)
/// - Outside `[...]`, escape literal `{` (not starting `{m}`, `{m,}`, `{m,n}`) and literal `}`
pub fn js_pattern_to_rust(src: &str) -> String {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + 8);
    let mut i = 0;
    let mut in_class = false;
    let mut class_item_start = 0usize; // index in `bytes` where the class items start (after `[` or `[^`)
    let mut prev_was_shorthand = false;

    while i < len {
        let b = bytes[i];
        if b == b'\\' {
            out.push('\\');
            i += 1;
            if i < len {
                let next = src[i..].chars().next().unwrap();
                out.push(next);
                prev_was_shorthand = in_class && matches!(next, 'd' | 'D' | 'w' | 'W' | 's' | 'S');
                i += next.len_utf8();
            } else {
                prev_was_shorthand = false;
            }
            continue;
        }

        if in_class {
            if b == b']' && i > class_item_start {
                in_class = false;
                prev_was_shorthand = false;
                out.push(']');
                i += 1;
                continue;
            }
            if b == b'-' && i > class_item_start && i + 1 < len && bytes[i + 1] != b']' {
                let next_is_shorthand = bytes[i + 1] == b'\\'
                    && i + 2 < len
                    && matches!(bytes[i + 2], b'd' | b'D' | b'w' | b'W' | b's' | b'S');
                if prev_was_shorthand || next_is_shorthand {
                    out.push_str(r"\-");
                    prev_was_shorthand = false;
                    i += 1;
                    continue;
                }
            }
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            prev_was_shorthand = false;
            i += ch.len_utf8();
            continue;
        }

        match b {
            b'[' => {
                // Empty / negated-empty JS character classes.
                if i + 1 < len && bytes[i + 1] == b']' {
                    out.push_str(r"[^\s\S]");
                    i += 2;
                } else if i + 2 < len && bytes[i + 1] == b'^' && bytes[i + 2] == b']' {
                    out.push_str(r"[\s\S]");
                    i += 3;
                } else {
                    in_class = true;
                    prev_was_shorthand = false;
                    out.push('[');
                    i += 1;
                    if i < len && bytes[i] == b'^' {
                        out.push('^');
                        i += 1;
                    }
                    class_item_start = i;
                }
            }
            b'{' => {
                if let Some(end) = quantifier_end(bytes, i) {
                    out.push_str(&src[i..end]);
                    i = end;
                } else {
                    out.push_str(r"\{");
                    i += 1;
                }
            }
            b'}' => {
                out.push_str(r"\}");
                i += 1;
            }
            _ => {
                let ch = src[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}

/// If `bytes[start..]` begins with a valid `{m}`, `{m,}`, or `{m,n}` quantifier, return the byte
/// index right after its closing `}`.
fn quantifier_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    let d1 = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == d1 || i >= bytes.len() {
        return None;
    }
    if bytes[i] == b'}' {
        return Some(i + 1);
    }
    if bytes[i] == b',' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'}' {
            return Some(i + 1);
        }
    }
    None
}
