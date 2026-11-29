//! The seven `editor.action.transformTo*` commands, ported from VS Code 1.143.0
//! `linesOperations` with its regexes (offsets into the workbench bundle; 1.141.0 WB 3098978):
//! base `qZ` 3105823, upper `x7i` 3106384, lower `_7i` 3106560, title `sXt` 3107044, snake
//! `ZSt` 3107419, camel `eyt` 3107879, pascal `aXt` 3108526, kebab `cXt` 3109179.
//!
//! Each non-empty selection has its text transformed; an empty one transforms the word at the
//! cursor (`getConfiguredWordAtPosition`: [`words::word_at`] with `editor.wordSeparators`) and
//! is skipped when there is none. The edits go through `executeEdits` with no cursor state
//! ([`multi_edit::execute_edits_to_markers`]): overlapping edits change nothing (pre-audit
//! T11-09), and the cursors follow their own markers (T11-08).
//!
//! JavaScript's `m` flag makes `^` and `$` match at `\n` and `\r`; the regexes here use
//! `(?mR)`. `substring(0, 1)` / `charAt(0)` take one UTF-16 unit, so a char outside the BMP is
//! never upper-cased as a first char; [`first_upper`] keeps that.
//!
//! Deviation (plan): upper and lower case are Rust's `to_uppercase` / `to_lowercase`, not
//! locale-aware (`toLocaleUpperCase` with the display language, `en` by default).
use crate::{Editor, EditorError, multi_edit, words};
use nv_command::Args;
use regex::{Captures, Regex};
use std::ops::Range;
use std::sync::LazyLock;

type R = Result<(), EditorError>;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("transform regexes compile")
}

/// `titleBoundary` (`gmu`).
static TITLE_BOUNDARY: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?mR)(^|[^\p{L}\p{N}']|((^|\P{L})'))\p{L}"));
/// `caseBoundary` (`gmu`, snake and kebab).
static CASE_BOUNDARY: LazyLock<Regex> = LazyLock::new(|| regex(r"(\p{Ll})(\p{Lu})"));
/// Snake's `singleLetters` (`gmu`).
static SNAKE_SINGLE_LETTERS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(\p{Lu}|\p{N})(\p{Lu})(\p{Ll})"));
/// Kebab's `singleLetters` (`gmu`).
static KEBAB_SINGLE_LETTERS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(\p{Lu}|\p{N})(\p{Lu}\p{Ll})"));
/// Kebab's `underscoreBoundary` (`gm`).
static UNDERSCORE_BOUNDARY: LazyLock<Regex> = LazyLock::new(|| regex(r"(\S)(_)(\S)"));
/// Camel's `singleLineWordBoundary` `[_\s-]+`: JavaScript's `\s` is White_Space without U+0085,
/// plus U+FEFF.
static SINGLE_LINE_WORD_BOUNDARY: LazyLock<Regex> =
    LazyLock::new(|| regex(r"[_\x{FEFF}[\s&&[^\x{85}]]-]+"));
/// Camel's `multiLineWordBoundary`.
static MULTI_LINE_WORD_BOUNDARY: LazyLock<Regex> = LazyLock::new(|| regex(r"[_-]+"));
/// Camel's `validWordStart` (`gmu`; pre-audit T11-05).
static VALID_WORD_START: LazyLock<Regex> = LazyLock::new(|| regex(r"(?mR)^(\p{Lu}[^\p{Lu}])"));
/// Pascal's `wordBoundary` (`gm`).
static PASCAL_WORD_BOUNDARY: LazyLock<Regex> = LazyLock::new(|| regex(r"[_ \t-]"));
/// Pascal's `upperCaseWordMatcher` (`mu`; pre-audit T11-06).
static UPPER_CASE_WORD: LazyLock<Regex> = LazyLock::new(|| regex(r"(?mR)^\p{Lu}+$"));

pub fn to_upper(s: &str) -> String {
    s.to_uppercase()
}

pub fn to_lower(s: &str) -> String {
    s.to_lowercase()
}

/// `s.substring(0, 1).toLocaleUpperCase() + s.substring(1)`: a char outside the BMP is half a
/// surrogate pair there, which has no upper case.
fn first_upper(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.len_utf16() == 1 => c.to_uppercase().chain(chars).collect(),
        _ => s.to_string(),
    }
}

/// Lower case, then every `titleBoundary` match upper-cased.
pub fn to_title_case(s: &str) -> String {
    TITLE_BOUNDARY
        .replace_all(&to_lower(s), |c: &Captures| to_upper(&c[0]))
        .into_owned()
}

/// `$1_$2` at each case boundary, `$1_$2$3` before the last capital of a run, then lower case.
pub fn to_snake_case(s: &str) -> String {
    let s = CASE_BOUNDARY.replace_all(s, |c: &Captures| format!("{}_{}", &c[1], &c[2]));
    let s = SNAKE_SINGLE_LETTERS
        .replace_all(&s, |c: &Captures| format!("{}_{}{}", &c[1], &c[2], &c[3]));
    to_lower(&s)
}

/// Split on `[_\s-]+` (`[_-]+` when the text holds a line break); the first part has a capital
/// followed by a non-capital lower-cased at each line start; the others start upper-cased.
pub fn to_camel_case(s: &str) -> String {
    let boundary = if s.contains(['\r', '\n']) {
        &*MULTI_LINE_WORD_BOUNDARY
    } else {
        &*SINGLE_LINE_WORD_BOUNDARY
    };
    let mut parts = boundary.split(s);
    let first = parts.next().unwrap_or("");
    let mut out = VALID_WORD_START
        .replace_all(first, |c: &Captures| to_lower(&c[0]))
        .into_owned();
    for part in parts {
        out.push_str(&first_upper(part));
    }
    out
}

/// Split after each `.` (keeping it), then on each of `_`, space, tab and `-`; every part
/// starts upper-cased, and a part longer than one UTF-16 unit with an all-capitals line keeps
/// only its first char upper case.
pub fn to_pascal_case(s: &str) -> String {
    let mut out = String::new();
    for piece in s.split_inclusive('.') {
        for part in PASCAL_WORD_BOUNDARY.split(piece) {
            let l = first_upper(part);
            let units: usize = l.chars().map(char::len_utf16).sum();
            if units > 1 && UPPER_CASE_WORD.is_match(&l) {
                // `l.charAt(0) + l.slice(1).toLocaleLowerCase()`: one UTF-16 unit kept.
                let first = l.chars().next().filter(|c| c.len_utf16() == 1);
                match first {
                    Some(c) => {
                        out.push(c);
                        out.push_str(&to_lower(&l[c.len_utf8()..]));
                    }
                    // Half a surrogate pair stays, the other half has no case.
                    None => out.push_str(&l),
                }
            } else {
                out.push_str(&l);
            }
        }
    }
    out
}

/// `$1-$3` for an underscore between non-spaces, `$1-$2` at case boundaries and before a
/// capital and lower-case pair after a capital or digit, then lower case.
pub fn to_kebab_case(s: &str) -> String {
    let s = UNDERSCORE_BOUNDARY.replace_all(s, |c: &Captures| format!("{}-{}", &c[1], &c[3]));
    let s = CASE_BOUNDARY.replace_all(&s, |c: &Captures| format!("{}-{}", &c[1], &c[2]));
    let s = KEBAB_SINGLE_LETTERS.replace_all(&s, |c: &Captures| format!("{}-{}", &c[1], &c[2]));
    to_lower(&s)
}

/// `qZ.run`: one replace per selection (or the word at a cursor), through `executeEdits`.
fn transform(ed: &mut Editor, f: fn(&str) -> String) -> R {
    if ed.options.read_only {
        return Ok(());
    }
    let rope = ed.rope();
    let seps = ed.options.word_separators.clone();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for s in ed.selections.ranges() {
        let range = if s.is_empty() {
            let row = rope.byte_to_line(s.head);
            let start = rope.line_range(row).start;
            let line = rope.line_text(row);
            let Some(word) = words::word_at(&line, s.head - start, &seps) else {
                continue;
            };
            start + word.start..start + word.end
        } else {
            s.range()
        };
        let text = f(&rope.slice(range.clone()));
        edits.push((range, text));
    }
    multi_edit::execute_edits_to_markers(ed, edits)
}

pub(crate) fn transform_to_uppercase(ed: &mut Editor, _: &Args) -> R {
    transform(ed, to_upper)
}

pub(crate) fn transform_to_lowercase(ed: &mut Editor, _: &Args) -> R {
    transform(ed, to_lower)
}

pub(crate) fn transform_to_titlecase(ed: &mut Editor, _: &Args) -> R {
    transform(ed, to_title_case)
}

pub(crate) fn transform_to_snakecase(ed: &mut Editor, _: &Args) -> R {
    transform(ed, to_snake_case)
}

pub(crate) fn transform_to_camelcase(ed: &mut Editor, _: &Args) -> R {
    transform(ed, to_camel_case)
}

pub(crate) fn transform_to_pascalcase(ed: &mut Editor, _: &Args) -> R {
    transform(ed, to_pascal_case)
}

pub(crate) fn transform_to_kebabcase(ed: &mut Editor, _: &Args) -> R {
    transform(ed, to_kebab_case)
}
