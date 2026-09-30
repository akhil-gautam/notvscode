//! VS Code `when` clause grammar:
//!   expr  := or
//!   or    := and ('||' and)*
//!   and   := not ('&&' not)*
//!   not   := '!' not | primary
//!   primary := '(' expr ')' | KEY (op VALUE)?
//!   op    := '==' | '!=' | '>' | '>=' | '<' | '<=' | '=~' | 'in' | 'not' 'in'
//!   VALUE := 'quoted' | /regex/flags | bare-token
use crate::context::{ContextKeys, Value};
use regex::Regex;

#[derive(Clone, Debug)]
pub enum WhenExpr {
    Key(String),
    Not(Box<WhenExpr>),
    And(Vec<WhenExpr>),
    Or(Vec<WhenExpr>),
    Eq(String, Literal),
    Neq(String, Literal),
    Gt(String, f64),
    Gte(String, f64),
    Lt(String, f64),
    Lte(String, f64),
    Regex(String, Regex),
    In(String, String),
    NotIn(String, String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Str(String),
    Bool(bool),
    Num(f64),
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WhenParseError {
    #[error("empty when clause")]
    Empty,
    #[error("unexpected token `{0}` at {1}")]
    Unexpected(String, usize),
    #[error("unexpected end of clause")]
    Eof,
    #[error("invalid regex: {0}")]
    BadRegex(String),
    #[error("when clause nested too deeply (limit {MAX_DEPTH})")]
    TooDeep,
}

/// Maximum nesting of `!` and `(` so hostile input cannot overflow the parser's stack.
const MAX_DEPTH: usize = 64;

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    LParen,
    RParen,
    Bang,
    And,
    Or,
    Op(&'static str), // == != > >= < <= =~
    Word(String),     // bare identifier or value
    Quoted(String),
    Regex(String, String), // pattern, flags
}

/// Length in bytes of the regex literal body starting just after the opening `/`, i.e. the
/// offset of the terminating `/`. A backslash escapes the next character (so `\/` does not
/// terminate) and a `/` inside a `[...]` character class does not terminate either.
fn regex_body_end(rest: &str) -> Option<usize> {
    let mut escaped = false;
    let mut in_class = false;
    for (off, ch) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '[' => in_class = true,
            ']' => in_class = false,
            '/' if !in_class => return Some(off),
            _ => {}
        }
    }
    None
}

fn tokenize(s: &str) -> Result<Vec<(Tok, usize)>, WhenParseError> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    // `i` always sits on a char boundary: every branch advances by a whole char or by
    // ASCII-only delimiters, so slicing `s` at `i` never panics on non-ASCII input.
    while let Some(c) = s[i..].chars().next() {
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let start = i;
        let tok = match c {
            '(' => {
                i += 1;
                Tok::LParen
            }
            ')' => {
                i += 1;
                Tok::RParen
            }
            '!' if b.get(i + 1) == Some(&b'=') => {
                i += 2;
                Tok::Op("!=")
            }
            '!' => {
                i += 1;
                Tok::Bang
            }
            '&' if b.get(i + 1) == Some(&b'&') => {
                i += 2;
                Tok::And
            }
            '|' if b.get(i + 1) == Some(&b'|') => {
                i += 2;
                Tok::Or
            }
            '=' if b.get(i + 1) == Some(&b'=') => {
                i += 2;
                Tok::Op("==")
            }
            '=' if b.get(i + 1) == Some(&b'~') => {
                i += 2;
                Tok::Op("=~")
            }
            '>' if b.get(i + 1) == Some(&b'=') => {
                i += 2;
                Tok::Op(">=")
            }
            '<' if b.get(i + 1) == Some(&b'=') => {
                i += 2;
                Tok::Op("<=")
            }
            '>' => {
                i += 1;
                Tok::Op(">")
            }
            '<' => {
                i += 1;
                Tok::Op("<")
            }
            '\'' => {
                let end = s[i + 1..].find('\'').ok_or(WhenParseError::Eof)? + i + 1;
                let t = Tok::Quoted(s[i + 1..end].to_string());
                i = end + 1;
                t
            }
            '/' => {
                let end = regex_body_end(&s[i + 1..]).ok_or(WhenParseError::Eof)? + i + 1;
                let pat = s[i + 1..end].to_string();
                i = end + 1;
                let fstart = i;
                while i < b.len() && b[i].is_ascii_alphabetic() {
                    i += 1;
                }
                Tok::Regex(pat, s[fstart..i].to_string())
            }
            _ => {
                for ch in s[i..].chars() {
                    if ch.is_whitespace()
                        || matches!(ch, '(' | ')' | '&' | '|' | '=' | '!' | '<' | '>')
                    {
                        break;
                    }
                    i += ch.len_utf8();
                }
                if i == start {
                    return Err(WhenParseError::Unexpected(c.to_string(), start));
                }
                Tok::Word(s[start..i].to_string())
            }
        };
        out.push((tok, start));
    }
    Ok(out)
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.0)
    }
    fn next(&mut self) -> Option<(Tok, usize)> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn or(&mut self) -> Result<WhenExpr, WhenParseError> {
        let mut items = vec![self.and()?];
        while self.peek() == Some(&Tok::Or) {
            self.next();
            items.push(self.and()?);
        }
        Ok(if items.len() == 1 {
            items.pop().unwrap()
        } else {
            WhenExpr::Or(items)
        })
    }

    fn and(&mut self) -> Result<WhenExpr, WhenParseError> {
        let mut items = vec![self.not()?];
        while self.peek() == Some(&Tok::And) {
            self.next();
            items.push(self.not()?);
        }
        Ok(if items.len() == 1 {
            items.pop().unwrap()
        } else {
            WhenExpr::And(items)
        })
    }

    /// Every recursive cycle (`!` chains and parenthesised groups) passes through here,
    /// so this is the single place that bounds nesting depth.
    fn not(&mut self) -> Result<WhenExpr, WhenParseError> {
        if self.depth >= MAX_DEPTH {
            return Err(WhenParseError::TooDeep);
        }
        self.depth += 1;
        let result = self.not_inner();
        self.depth -= 1;
        result
    }

    fn not_inner(&mut self) -> Result<WhenExpr, WhenParseError> {
        if self.peek() == Some(&Tok::Bang) {
            self.next();
            return Ok(WhenExpr::Not(Box::new(self.not()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<WhenExpr, WhenParseError> {
        match self.next() {
            Some((Tok::LParen, _)) => {
                let e = self.or()?;
                match self.next() {
                    Some((Tok::RParen, _)) => Ok(e),
                    Some((t, p)) => Err(WhenParseError::Unexpected(format!("{t:?}"), p)),
                    None => Err(WhenParseError::Eof),
                }
            }
            Some((Tok::Word(key), _)) => self.comparison(key),
            Some((t, p)) => Err(WhenParseError::Unexpected(format!("{t:?}"), p)),
            None => Err(WhenParseError::Eof),
        }
    }

    fn comparison(&mut self, key: String) -> Result<WhenExpr, WhenParseError> {
        match self.peek().cloned() {
            Some(Tok::Op(op)) => {
                self.next();
                match op {
                    "=~" => match self.next() {
                        Some((Tok::Regex(pat, flags), _)) => {
                            let src = if flags.contains('i') {
                                format!("(?i){pat}")
                            } else {
                                pat
                            };
                            let re = Regex::new(&src)
                                .map_err(|e| WhenParseError::BadRegex(e.to_string()))?;
                            Ok(WhenExpr::Regex(key, re))
                        }
                        Some((t, p)) => Err(WhenParseError::Unexpected(format!("{t:?}"), p)),
                        None => Err(WhenParseError::Eof),
                    },
                    ">" | ">=" | "<" | "<=" => {
                        let n = self.number()?;
                        Ok(match op {
                            ">" => WhenExpr::Gt(key, n),
                            ">=" => WhenExpr::Gte(key, n),
                            "<" => WhenExpr::Lt(key, n),
                            _ => WhenExpr::Lte(key, n),
                        })
                    }
                    "==" | "!=" => {
                        let lit = self.literal()?;
                        Ok(if op == "==" {
                            WhenExpr::Eq(key, lit)
                        } else {
                            WhenExpr::Neq(key, lit)
                        })
                    }
                    _ => unreachable!(),
                }
            }
            Some(Tok::Word(w)) if w == "in" => {
                self.next();
                let rhs = self.word()?;
                Ok(WhenExpr::In(key, rhs))
            }
            Some(Tok::Word(w)) if w == "not" => {
                self.next();
                match self.next() {
                    Some((Tok::Word(w2), _)) if w2 == "in" => {
                        let rhs = self.word()?;
                        Ok(WhenExpr::NotIn(key, rhs))
                    }
                    Some((t, p)) => Err(WhenParseError::Unexpected(format!("{t:?}"), p)),
                    None => Err(WhenParseError::Eof),
                }
            }
            _ => Ok(WhenExpr::Key(key)),
        }
    }

    fn word(&mut self) -> Result<String, WhenParseError> {
        match self.next() {
            Some((Tok::Word(w), _)) => Ok(w),
            Some((t, p)) => Err(WhenParseError::Unexpected(format!("{t:?}"), p)),
            None => Err(WhenParseError::Eof),
        }
    }

    fn number(&mut self) -> Result<f64, WhenParseError> {
        let (t, p) = self.next().ok_or(WhenParseError::Eof)?;
        match t {
            Tok::Word(w) => w.parse().map_err(|_| WhenParseError::Unexpected(w, p)),
            Tok::Quoted(w) => w.parse().map_err(|_| WhenParseError::Unexpected(w, p)),
            other => Err(WhenParseError::Unexpected(format!("{other:?}"), p)),
        }
    }

    fn literal(&mut self) -> Result<Literal, WhenParseError> {
        let (t, p) = self.next().ok_or(WhenParseError::Eof)?;
        Ok(match t {
            Tok::Quoted(s) => Literal::Str(s),
            Tok::Word(w) => match w.as_str() {
                "true" => Literal::Bool(true),
                "false" => Literal::Bool(false),
                _ => w
                    .parse::<f64>()
                    .map(Literal::Num)
                    .unwrap_or(Literal::Str(w)),
            },
            other => return Err(WhenParseError::Unexpected(format!("{other:?}"), p)),
        })
    }
}

impl WhenExpr {
    pub fn parse(s: &str) -> Result<WhenExpr, WhenParseError> {
        if s.trim().is_empty() {
            return Err(WhenParseError::Empty);
        }
        let mut p = Parser {
            toks: tokenize(s)?,
            pos: 0,
            depth: 0,
        };
        let e = p.or()?;
        if let Some((t, pos)) = p.next() {
            return Err(WhenParseError::Unexpected(format!("{t:?}"), pos));
        }
        Ok(e)
    }

    pub fn eval(&self, ctx: &ContextKeys) -> bool {
        match self {
            WhenExpr::Key(k) => ctx.is_true(k),
            WhenExpr::Not(e) => !e.eval(ctx),
            WhenExpr::And(v) => v.iter().all(|e| e.eval(ctx)),
            WhenExpr::Or(v) => v.iter().any(|e| e.eval(ctx)),
            WhenExpr::Eq(k, lit) => lit_eq(ctx.get(k), lit),
            WhenExpr::Neq(k, lit) => !lit_eq(ctx.get(k), lit),
            WhenExpr::Gt(k, n) => num(ctx.get(k)).is_some_and(|v| v > *n),
            WhenExpr::Gte(k, n) => num(ctx.get(k)).is_some_and(|v| v >= *n),
            WhenExpr::Lt(k, n) => num(ctx.get(k)).is_some_and(|v| v < *n),
            WhenExpr::Lte(k, n) => num(ctx.get(k)).is_some_and(|v| v <= *n),
            WhenExpr::Regex(k, re) => str_of(ctx.get(k)).is_some_and(|s| re.is_match(&s)),
            WhenExpr::In(k, list_key) => in_list(ctx, k, list_key),
            WhenExpr::NotIn(k, list_key) => !in_list(ctx, k, list_key),
        }
    }
}

impl WhenExpr {
    /// VS Code `implies` (`OFt`): does `self` being true make `other` true, judged
    /// structurally? `a && b` implies `a`; `a` implies `a || x`; `a || b` implies an `||`
    /// holding both; anything else only an equivalent clause. Operands are compared by
    /// canonical form.
    pub fn implies(&self, other: &WhenExpr) -> bool {
        fn operands(e: &WhenExpr, and: bool) -> Vec<String> {
            let mut out = Vec::new();
            flatten(e, and, &mut out);
            out
        }
        fn flatten(e: &WhenExpr, and: bool, out: &mut Vec<String>) {
            match (e, and) {
                (WhenExpr::And(v), true) | (WhenExpr::Or(v), false) => {
                    v.iter().for_each(|e| flatten(e, and, out))
                }
                _ => out.push(e.canonical()),
            }
        }
        fn subset(small: &[String], big: &[String]) -> bool {
            small.iter().all(|s| big.contains(s))
        }
        let constant = |e: &WhenExpr, value: bool| e.canonical() == value.to_string();
        if constant(self, false) || constant(other, true) {
            return true;
        }
        match (self, other) {
            (WhenExpr::Or(_), WhenExpr::Or(_)) => {
                subset(&operands(self, false), &operands(other, false))
            }
            (WhenExpr::Or(_), _) => false,
            (_, WhenExpr::Or(v)) => v.iter().any(|q| self.implies(q)),
            (WhenExpr::And(_), WhenExpr::And(_)) => {
                subset(&operands(other, true), &operands(self, true))
            }
            (WhenExpr::And(v), _) => v.iter().any(|p| p.implies(other)),
            _ => self.canonical() == other.canonical(),
        }
    }

    /// A normal form for comparing clauses: nested `&&` / `||` groups of the same operator
    /// flattened, operands de-duplicated and sorted, `k == true` / `k != false` written as `k`
    /// and `k == false` / `k != true` as `!k` (VS Code's `ContextKeyEqualsExpr.create`),
    /// literals and regexes (with their flags) printed back. Two clauses with the same
    /// canonical form are equivalent, which is what a `-command` removal's `when` must be to
    /// remove a binding.
    pub fn canonical(&self) -> String {
        fn lit(l: &Literal) -> String {
            match l {
                Literal::Str(s) => format!("'{s}'"),
                Literal::Bool(b) => b.to_string(),
                Literal::Num(n) => n.to_string(),
            }
        }
        fn flatten(e: &WhenExpr, and: bool, out: &mut Vec<String>) {
            match (e, and) {
                (WhenExpr::And(v), true) | (WhenExpr::Or(v), false) => {
                    v.iter().for_each(|e| flatten(e, and, out))
                }
                _ => out.push(e.canonical()),
            }
        }
        fn join(v: &[WhenExpr], and: bool) -> String {
            let mut parts = Vec::new();
            v.iter().for_each(|e| flatten(e, and, &mut parts));
            parts.sort();
            parts.dedup();
            if parts.len() == 1 {
                return parts.pop().unwrap_or_default();
            }
            format!("({})", parts.join(if and { " && " } else { " || " }))
        }
        match self {
            WhenExpr::Key(k) => k.clone(),
            WhenExpr::Not(e) => format!("!{}", e.canonical()),
            WhenExpr::And(v) => join(v, true),
            WhenExpr::Or(v) => join(v, false),
            WhenExpr::Eq(k, Literal::Bool(true)) | WhenExpr::Neq(k, Literal::Bool(false)) => {
                k.clone()
            }
            WhenExpr::Eq(k, Literal::Bool(false)) | WhenExpr::Neq(k, Literal::Bool(true)) => {
                format!("!{k}")
            }
            WhenExpr::Eq(k, l) => format!("{k} == {}", lit(l)),
            WhenExpr::Neq(k, l) => format!("{k} != {}", lit(l)),
            WhenExpr::Gt(k, n) => format!("{k} > {n}"),
            WhenExpr::Gte(k, n) => format!("{k} >= {n}"),
            WhenExpr::Lt(k, n) => format!("{k} < {n}"),
            WhenExpr::Lte(k, n) => format!("{k} <= {n}"),
            WhenExpr::Regex(k, re) => format!("{k} =~ /{}/", re.as_str()),
            WhenExpr::In(k, list) => format!("{k} in {list}"),
            WhenExpr::NotIn(k, list) => format!("{k} not in {list}"),
        }
    }

    /// Every context key the clause reads (for `in`, both the key and the list key), in
    /// order of first appearance, without duplicates.
    pub fn keys(&self) -> Vec<&str> {
        fn walk<'a>(e: &'a WhenExpr, out: &mut Vec<&'a str>) {
            let mut push = |k: &'a str| {
                if !out.contains(&k) {
                    out.push(k);
                }
            };
            match e {
                WhenExpr::Not(e) => walk(e, out),
                WhenExpr::And(v) | WhenExpr::Or(v) => v.iter().for_each(|e| walk(e, out)),
                WhenExpr::Key(k)
                | WhenExpr::Eq(k, _)
                | WhenExpr::Neq(k, _)
                | WhenExpr::Gt(k, _)
                | WhenExpr::Gte(k, _)
                | WhenExpr::Lt(k, _)
                | WhenExpr::Lte(k, _)
                | WhenExpr::Regex(k, _) => push(k),
                WhenExpr::In(k, list) | WhenExpr::NotIn(k, list) => {
                    push(k);
                    push(list);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, &mut out);
        out
    }
}

fn num(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Num(n)) => Some(*n),
        Some(Value::Str(s)) => s.parse().ok(),
        _ => None,
    }
}

fn str_of(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::Str(s)) => Some(s.clone()),
        Some(Value::Bool(b)) => Some(b.to_string()),
        Some(Value::Num(n)) => Some(n.to_string()),
        None => None,
    }
}

fn lit_eq(v: Option<&Value>, lit: &Literal) -> bool {
    match (v, lit) {
        // An unset key is falsy: `key == false` holds, matching VS Code's rewrite to `!key`.
        (None, Literal::Bool(l)) => !*l,
        (None, _) => false,
        (Some(Value::Bool(b)), Literal::Bool(l)) => b == l,
        (Some(Value::Bool(b)), Literal::Str(s)) => b.to_string() == *s,
        (Some(Value::Num(n)), Literal::Num(l)) => n == l,
        (Some(Value::Num(n)), Literal::Str(s)) => s.parse::<f64>().ok() == Some(*n),
        (Some(Value::Str(s)), Literal::Str(l)) => s == l,
        (Some(Value::Str(s)), Literal::Bool(b)) => s == &b.to_string(),
        (Some(Value::Str(s)), Literal::Num(n)) => s.parse::<f64>().ok() == Some(*n),
        _ => false,
    }
}

/// `key in listKey`: the value of `listKey` is a comma-separated string (or a Str/Bool
/// matched by equality); membership is exact string match.
fn in_list(ctx: &ContextKeys, key: &str, list_key: &str) -> bool {
    let Some(needle) = str_of(ctx.get(key)) else {
        return false;
    };
    match ctx.get(list_key) {
        Some(Value::Str(s)) => s.split(',').map(str::trim).any(|item| item == needle),
        _ => false,
    }
}
