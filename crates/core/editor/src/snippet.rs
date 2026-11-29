//! VS Code's snippet syntax (`snippetParser.ts`): tabstops (`$1`, `${1}`), placeholders
//! (`${1:text}`, nestable), choices (`${1|a,b|}`), variables (`$NAME`, `${NAME:default}`)
//! and transforms (`${1/regex/format/flags}`). Anything that does not parse is text, as in
//! VS Code; `\$`, `\}` and `\\` escape.
use regex::{Regex, RegexBuilder};
use std::collections::{HashMap, HashSet};

/// How deep placeholders and variables nest before the snippet is inserted as plain text:
/// the parser and the tree walkers recurse once per level. Mirroring copies count too.
pub const MAX_NESTING: usize = 100;
/// The most markers (text, placeholders, variables) mirroring may expand a snippet to, and
/// the longest snippet or expanded text, in bytes; past them it is plain text. A server's
/// snippet can mirror itself exponentially.
pub const MAX_MARKERS: usize = 20_000;
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// The most transforms (each compiles a regex) a snippet may have.
const MAX_TRANSFORMS: usize = 100;
/// The most regex compiles a snippet may attempt, accepted or not: a pattern can parse
/// and still cost time to build before it is refused.
const MAX_COMPILES: usize = 300;
/// What one transform's regex may build (the crate's default is 10 MB).
const REGEX_SIZE_LIMIT: usize = 256 * 1024;
/// The longest transform pattern, in bytes. Real ones are under 200; the regex crate
/// parses a pattern into a syntax tree before any size limit applies, and one `\w` is a
/// class of kilobytes there.
const MAX_PATTERN: usize = 4096;
/// Tokens the parser may read per byte of the snippet, backtracking included, before it
/// gives up: an input that makes it rescan the rest again and again (`${a/` repeated)
/// costs time in proportion to its size, not its square.
const STEPS_PER_BYTE: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub enum Marker {
    Text(String),
    Placeholder(Placeholder),
    Variable(Variable),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placeholder {
    pub index: u32,
    pub children: Vec<Marker>,
    /// `${1|one,two|}`: the options (the first is the placeholder's text).
    pub choice: Option<Vec<String>>,
    pub transform: Option<Transform>,
}

impl Placeholder {
    pub fn is_final(&self) -> bool {
        self.index == 0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    pub name: String,
    /// The default, until a resolver gives the value.
    pub children: Vec<Marker>,
    pub transform: Option<Transform>,
}

/// `/regex/format/flags`.
#[derive(Clone, Debug)]
pub struct Transform {
    pub regex: Regex,
    pub global: bool,
    pub format: Vec<FormatPart>,
}

impl PartialEq for Transform {
    fn eq(&self, other: &Self) -> bool {
        self.regex.as_str() == other.regex.as_str()
            && self.global == other.global
            && self.format == other.format
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FormatPart {
    Text(String),
    /// `$1`, `${1:/upcase}`, `${1:+if}`, `${1:-else}`, `${1:?if:else}`, `${1:else}`.
    Group {
        index: usize,
        shorthand: Option<String>,
        if_value: Option<String>,
        else_value: Option<String>,
    },
}

impl FormatPart {
    /// `FormatString.resolve`.
    fn resolve(&self, value: &str) -> String {
        let FormatPart::Group {
            shorthand,
            if_value,
            else_value,
            ..
        } = self
        else {
            return String::new();
        };
        let words = || {
            static WORDS: std::sync::LazyLock<Regex> =
                std::sync::LazyLock::new(|| Regex::new("(?i)[a-z0-9]+").expect("valid"));
            WORDS
                .find_iter(value)
                .map(|m| m.as_str().to_string())
                .collect::<Vec<_>>()
        };
        let cap = |w: &str, upper: bool| {
            let mut c = w.chars();
            match c.next() {
                Some(f) if upper => f.to_uppercase().chain(c).collect::<String>(),
                Some(f) => f.to_lowercase().chain(c).collect(),
                None => String::new(),
            }
        };
        match shorthand.as_deref() {
            Some("upcase") => return value.to_uppercase(),
            Some("downcase") => return value.to_lowercase(),
            Some("capitalize") => return cap(value, true),
            Some("pascalcase") => {
                let w = words();
                if w.is_empty() {
                    return value.to_string();
                }
                return w.iter().map(|w| cap(w, true)).collect();
            }
            Some("camelcase") => {
                let w = words();
                if w.is_empty() {
                    return value.to_string();
                }
                return w.iter().enumerate().map(|(i, w)| cap(w, i > 0)).collect();
            }
            Some("kebabcase") => {
                if value.is_empty() {
                    return String::new();
                }
                return to_kebab_case(value);
            }
            Some("snakecase") => {
                if value.is_empty() {
                    return String::new();
                }
                return to_snake_case(value);
            }
            _ => {}
        }
        match (value.is_empty(), if_value, else_value) {
            (false, Some(v), _) => v.clone(),
            (true, _, Some(v)) => v.clone(),
            _ => value.to_string(),
        }
    }
}

impl Transform {
    /// `Transform.resolve`: the regex's matches in `value` replaced by the format; without
    /// a match, a format with an else branch still runs. The result is at most
    /// [`MAX_TEXT_BYTES`]: past that the transform fails and `value` stays as it was.
    pub fn resolve(&self, value: &str) -> String {
        self.resolve_within(value, MAX_TEXT_BYTES)
            .unwrap_or_else(|| value.to_string())
    }

    /// [`Transform::resolve`], failing (`None`) once the result would pass `limit` bytes.
    /// The format runs once per match, so the output is matches x format: it is checked
    /// part by part, before a part is appended, and the work stops at the first excess.
    pub fn resolve_within(&self, value: &str, limit: usize) -> Option<String> {
        // Appends the format for one match's groups; false when it does not fit.
        let append = |out: &mut String, groups: &[Option<&str>]| -> bool {
            for part in &self.format {
                match part {
                    FormatPart::Text(t) => {
                        if out.len() + t.len() > limit {
                            return false;
                        }
                        out.push_str(t);
                    }
                    FormatPart::Group { index, .. } => {
                        let group =
                            part.resolve(groups.get(*index).copied().flatten().unwrap_or(""));
                        if out.len() + group.len() > limit {
                            return false;
                        }
                        out.push_str(&group);
                    }
                }
            }
            true
        };
        let mut matched = false;
        let mut out = String::new();
        let mut last = 0;
        for caps in self.regex.captures_iter(value) {
            let m = caps.get(0).expect("group 0");
            matched = true;
            if out.len() + (m.start() - last) > limit {
                return None;
            }
            out.push_str(&value[last..m.start()]);
            let groups: Vec<Option<&str>> = caps.iter().map(|g| g.map(|g| g.as_str())).collect();
            if !append(&mut out, &groups) {
                return None;
            }
            last = m.end();
            if !self.global {
                break;
            }
        }
        if out.len() + (value.len() - last) > limit {
            return None;
        }
        out.push_str(&value[last..]);
        let has_else = self
            .format
            .iter()
            .any(|p| matches!(p, FormatPart::Group { else_value: Some(e), .. } if !e.is_empty()));
        if !matched && has_else {
            let mut replaced = String::new();
            return append(&mut replaced, &[]).then_some(replaced);
        }
        Some(out)
    }
}

impl Marker {
    fn children(&self) -> &[Marker] {
        match self {
            Marker::Text(_) => &[],
            Marker::Placeholder(p) => &p.children,
            Marker::Variable(v) => &v.children,
        }
    }

    /// The text this marker inserts.
    pub fn text(&self) -> String {
        match self {
            Marker::Text(t) => t.clone(),
            Marker::Placeholder(p) => match &p.choice {
                Some(options) => options.first().cloned().unwrap_or_default(),
                None => p.children.iter().map(Marker::text).collect(),
            },
            Marker::Variable(v) => v.children.iter().map(Marker::text).collect(),
        }
    }
}

impl Marker {
    /// What a copy of this node and everything below it takes: its markers, and the heap
    /// bytes it owns (text, names, options, patterns, formats). Every kind and field is
    /// named, with no wildcard, so one that is added does not compile until it is charged;
    /// the budget in [`Snippet::parse`] charges this before any clone.
    fn weight(&self) -> (usize, usize) {
        let (mut markers, mut bytes) = (1, 0);
        match self {
            Marker::Text(t) => bytes += t.len(),
            Marker::Placeholder(Placeholder {
                index: _,
                children,
                choice,
                transform,
            }) => {
                bytes += choice_weight(choice) + transform_weight(transform);
                let (m, b) = weight_of(children);
                (markers, bytes) = (markers + m, bytes + b);
            }
            Marker::Variable(Variable {
                name,
                children,
                transform,
            }) => {
                bytes += name.len() + transform_weight(transform);
                let (m, b) = weight_of(children);
                (markers, bytes) = (markers + m, bytes + b);
            }
        }
        (markers, bytes)
    }
}

/// How many placeholders and variables nest in the deepest place of `ms`.
fn depth_of(ms: &[Marker]) -> usize {
    ms.iter()
        .map(|m| match m {
            Marker::Text(_) => 0,
            _ => 1 + depth_of(m.children()),
        })
        .max()
        .unwrap_or(0)
}

/// [`Marker::weight`] of each of `ms`, summed.
fn weight_of(ms: &[Marker]) -> (usize, usize) {
    ms.iter().fold((0, 0), |(n, b), m| {
        let (mn, mb) = m.weight();
        (n + mn, b + mb)
    })
}

/// What a choice's options take: their text and a `String` each.
fn choice_weight(choice: &Option<Vec<String>>) -> usize {
    choice.as_ref().map_or(0, |options| {
        options
            .iter()
            .map(|o| o.len() + std::mem::size_of::<String>())
            .sum()
    })
}

/// What a transform's copy takes: its pattern (the compiled regex is shared) and format.
fn transform_weight(transform: &Option<Transform>) -> usize {
    let Some(Transform {
        regex,
        global: _,
        format,
    }) = transform
    else {
        return 0;
    };
    let parts: usize = format
        .iter()
        .map(|part| {
            std::mem::size_of::<FormatPart>()
                + match part {
                    FormatPart::Text(t) => t.len(),
                    FormatPart::Group {
                        index: _,
                        shorthand,
                        if_value,
                        else_value,
                    } => [shorthand, if_value, else_value]
                        .into_iter()
                        .flatten()
                        .map(String::len)
                        .sum(),
                }
        })
        .sum();
    regex.as_str().len() + parts
}

/// Append `m`, joining it to a text marker before it.
fn push(children: &mut Vec<Marker>, m: Marker) {
    if let (Marker::Text(t), Some(Marker::Text(last))) = (&m, children.last_mut()) {
        last.push_str(t);
        return;
    }
    children.push(m);
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snippet {
    pub children: Vec<Marker>,
}

/// Where a text marker starts in a snippet's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextStart {
    /// At the snippet's start (the insertion point's line has its indentation already).
    SnippetStart,
    /// After a line break.
    LineStart,
    Inline,
}

/// Where a placeholder landed in a snippet's text.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceholderSpan {
    pub index: u32,
    pub range: std::ops::Range<usize>,
    /// The span of the placeholder this one is nested in.
    pub parent: Option<usize>,
    pub choice: Option<Vec<String>>,
    pub transform: Option<Transform>,
}

impl Snippet {
    /// `SnippetParser.parse(value, insertFinalTabstop)`: with `insert_final_tabstop`, a
    /// snippet with placeholders but no `$0` gets one at its end.
    pub fn parse(value: &str, insert_final_tabstop: bool) -> Snippet {
        let plain = || Snippet {
            children: vec![Marker::Text(value.to_string())],
        };
        if value.len() > MAX_TEXT_BYTES {
            return plain();
        }
        let mut p = Parser::new(value);
        let mut snippet = Snippet::default();
        while p.parse(&mut snippet.children) {}
        if p.overflow || !snippet.fill_placeholder_defaults() {
            return plain();
        }
        if snippet.text().len() > MAX_TEXT_BYTES {
            return plain();
        }
        if insert_final_tabstop
            && !snippet.spans().is_empty()
            && !snippet.spans().iter().any(|s| s.index == 0)
        {
            snippet.children.push(Marker::Placeholder(Placeholder {
                index: 0,
                children: Vec::new(),
                choice: None,
                transform: None,
            }));
        }
        snippet
    }

    /// How many placeholders and variables nest in the deepest place.
    pub fn depth(&self) -> usize {
        depth_of(&self.children)
    }

    /// The first placeholder of an index with text (or options) gives them to the others
    /// of that index, nested ones included (an index is not expanded inside itself).
    /// `false` when the expansion grows past [`MAX_MARKERS`].
    fn fill_placeholder_defaults(&mut self) -> bool {
        type Default = (usize, Vec<Marker>, Option<Vec<String>>);
        /// What expanding may still add: markers and bytes. Every copy made while
        /// expanding, the defaults collected first included, is charged before it is made.
        struct Budget {
            markers: usize,
            bytes: usize,
        }
        impl Budget {
            fn spent(&self) -> bool {
                self.markers == 0 || self.bytes == 0
            }
            /// Takes `markers` and `bytes` if there is that much left; otherwise the
            /// budget is spent.
            fn take(&mut self, markers: usize, bytes: usize) -> bool {
                if markers > self.markers || bytes > self.bytes {
                    self.markers = 0;
                    return false;
                }
                self.markers -= markers;
                self.bytes -= bytes;
                true
            }
        }
        fn collect(ms: &[Marker], n: &mut usize, d: &mut HashMap<u32, Default>, b: &mut Budget) {
            for m in ms {
                if b.spent() {
                    return;
                }
                if let Marker::Placeholder(p) = m {
                    *n += 1;
                    if !p.is_final()
                        && !d.contains_key(&p.index)
                        && (!p.children.is_empty() || p.choice.is_some())
                    {
                        let (markers, bytes) = weight_of(&p.children);
                        if !b.take(markers, bytes + choice_weight(&p.choice)) {
                            return;
                        }
                        d.insert(p.index, (*n, p.children.clone(), p.choice.clone()));
                    }
                }
                collect(m.children(), n, d, b);
            }
        }
        fn fill(
            ms: &mut [Marker],
            n: &mut Option<usize>,
            d: &HashMap<u32, Default>,
            expanding: &mut HashSet<u32>,
            budget: &mut Budget,
            depth: usize,
        ) {
            for m in ms {
                if budget.spent() {
                    return;
                }
                match m {
                    Marker::Placeholder(p) => {
                        // Placeholders of the original tree are counted; clones are not.
                        let me = n.as_mut().map(|n| {
                            *n += 1;
                            *n
                        });
                        let default = d.get(&p.index).filter(|(at, ..)| Some(*at) != me);
                        match default {
                            Some((_, children, choice))
                                if !p.is_final() && !expanding.contains(&p.index) =>
                            {
                                // The replaced children's placeholders keep their count.
                                if let Some(n) = n.as_mut() {
                                    *n += count(&p.children);
                                }
                                // A copy deepens the tree, and every walker (and the drop)
                                // recurses once per level: no deeper than the parser allows.
                                if depth + 1 + depth_of(children) > MAX_NESTING {
                                    budget.markers = 0;
                                    return;
                                }
                                // Checked before the copy is made.
                                let (markers, bytes) = weight_of(children);
                                let bytes = bytes + choice_weight(choice);
                                if !budget.take(markers, bytes) {
                                    return;
                                }
                                p.children = children.clone();
                                p.choice = choice.clone();
                                expanding.insert(p.index);
                                fill(&mut p.children, &mut None, d, expanding, budget, depth + 1);
                                expanding.remove(&p.index);
                            }
                            _ => fill(&mut p.children, n, d, expanding, budget, depth + 1),
                        }
                    }
                    Marker::Variable(v) => {
                        fill(&mut v.children, n, d, expanding, budget, depth + 1)
                    }
                    Marker::Text(_) => {}
                }
            }
        }
        fn count(ms: &[Marker]) -> usize {
            ms.iter()
                .map(|m| usize::from(matches!(m, Marker::Placeholder(_))) + count(m.children()))
                .sum()
        }
        let (markers, bytes) = weight_of(&self.children);
        let mut budget = Budget {
            markers: MAX_MARKERS.saturating_sub(markers),
            bytes: MAX_TEXT_BYTES.saturating_sub(bytes),
        };
        let mut defaults = HashMap::new();
        collect(&self.children, &mut 0, &mut defaults, &mut budget);
        fill(
            &mut self.children,
            &mut Some(0),
            &defaults,
            &mut HashSet::new(),
            &mut budget,
            0,
        );
        !budget.spent()
    }

    /// Replace each variable the resolver knows by its value (transformed); the others keep
    /// their default text. Every value kept is a copy, so they are counted: once the
    /// snippet's text would pass [`MAX_TEXT_BYTES`] the resolver is not asked again, and
    /// the variables left keep their defaults, as unknown ones do.
    pub fn resolve_variables(&mut self, resolve: &dyn Fn(&str) -> Option<String>) {
        /// The bytes the snippet's text may still grow by.
        struct Room(usize);
        fn walk(ms: &mut [Marker], resolve: &dyn Fn(&str) -> Option<String>, room: &mut Room) {
            for m in ms {
                match m {
                    Marker::Variable(v) => {
                        if room.0 == 0 {
                            walk(&mut v.children, resolve, room);
                            continue;
                        }
                        // The default is dropped when a value replaces it.
                        let freed = weight_of(&v.children).1;
                        let value = resolve(&v.name);
                        let value = match &v.transform {
                            // A transform that does not fit leaves the value as it was.
                            Some(t) => {
                                let value = value.unwrap_or_default();
                                Some(t.resolve_within(&value, room.0 + freed).unwrap_or(value))
                            }
                            None => value,
                        };
                        match value {
                            Some(value) if value.len() <= room.0 + freed => {
                                room.0 = room.0 + freed - value.len();
                                v.children = vec![Marker::Text(value)];
                            }
                            // Too much: this and every later variable keep their defaults.
                            Some(_) => {
                                room.0 = 0;
                                walk(&mut v.children, resolve, room);
                            }
                            None => walk(&mut v.children, resolve, room),
                        }
                    }
                    Marker::Placeholder(p) => walk(&mut p.children, resolve, room),
                    Marker::Text(_) => {}
                }
            }
        }
        let used = weight_of(&self.children).1;
        walk(
            &mut self.children,
            resolve,
            &mut Room(MAX_TEXT_BYTES.saturating_sub(used)),
        );
    }

    /// Map each text marker (not a choice's options) through `f`, given where it starts
    /// (VS Code `adjustWhitespace`).
    pub fn map_text(&mut self, f: &mut dyn FnMut(&str, TextStart) -> String) {
        fn walk(
            ms: &mut [Marker],
            start: &mut TextStart,
            f: &mut dyn FnMut(&str, TextStart) -> String,
        ) {
            for m in ms {
                let text = match m {
                    Marker::Text(t) => {
                        *t = f(t, *start);
                        t.clone()
                    }
                    Marker::Placeholder(p) if p.choice.is_some() => m.text(),
                    Marker::Placeholder(p) => {
                        walk(&mut p.children, start, f);
                        continue;
                    }
                    Marker::Variable(v) => {
                        walk(&mut v.children, start, f);
                        continue;
                    }
                };
                if !text.is_empty() {
                    *start = if text.ends_with('\n') || text.ends_with('\r') {
                        TextStart::LineStart
                    } else {
                        TextStart::Inline
                    };
                }
            }
        }
        walk(&mut self.children, &mut TextStart::SnippetStart, f);
    }

    pub fn text(&self) -> String {
        self.children.iter().map(Marker::text).collect()
    }

    /// Every placeholder with its byte range in [`Snippet::text`], outer before inner.
    pub fn spans(&self) -> Vec<PlaceholderSpan> {
        fn walk(
            ms: &[Marker],
            at: &mut usize,
            parent: Option<usize>,
            out: &mut Vec<PlaceholderSpan>,
        ) {
            for m in ms {
                match m {
                    Marker::Text(t) => *at += t.len(),
                    Marker::Placeholder(p) => {
                        let start = *at;
                        let me = out.len();
                        out.push(PlaceholderSpan {
                            index: p.index,
                            range: start..start,
                            parent,
                            choice: p.choice.clone(),
                            transform: p.transform.clone(),
                        });
                        match &p.choice {
                            Some(_) => *at += m.text().len(),
                            None => walk(&p.children, at, Some(me), out),
                        }
                        out[me].range.end = *at;
                    }
                    Marker::Variable(v) => walk(&v.children, at, parent, out),
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.children, &mut 0, None, &mut out);
        out
    }

    /// Rewrite every variable without a default whose name is not known into a numbered
    /// placeholder `${N:NAME}` starting after the highest placeholder index (T15-15,
    /// `SnippetBodyInsights`). Returns `true` if any variable was rewritten.
    pub fn rewrite_unknown_variables(&mut self, is_known: &dyn Fn(&str) -> bool) -> bool {
        fn max_index(markers: &[Marker]) -> u32 {
            let mut max = 0u32;
            for m in markers {
                match m {
                    Marker::Placeholder(p) => {
                        max = max.max(p.index).max(max_index(&p.children));
                    }
                    Marker::Variable(v) => {
                        max = max.max(max_index(&v.children));
                    }
                    Marker::Text(_) => {}
                }
            }
            max
        }
        fn rewrite(
            markers: &mut [Marker],
            is_known: &dyn Fn(&str) -> bool,
            next_idx: &mut u32,
            assigned: &mut HashMap<String, u32>,
            changed: &mut bool,
        ) {
            for m in markers.iter_mut() {
                match m {
                    Marker::Placeholder(p) => {
                        rewrite(&mut p.children, is_known, next_idx, assigned, changed);
                    }
                    Marker::Variable(v) => {
                        if v.children.is_empty() && !is_known(&v.name) {
                            let idx = *assigned.entry(v.name.clone()).or_insert_with(|| {
                                *next_idx += 1;
                                *next_idx
                            });
                            let name = v.name.clone();
                            *m = Marker::Placeholder(Placeholder {
                                index: idx,
                                children: vec![Marker::Text(name)],
                                choice: None,
                                transform: None,
                            });
                            *changed = true;
                        }
                    }
                    Marker::Text(_) => {}
                }
            }
        }
        let mut next_idx = max_index(&self.children);
        let mut assigned = HashMap::new();
        let mut changed = false;
        rewrite(
            &mut self.children,
            is_known,
            &mut next_idx,
            &mut assigned,
            &mut changed,
        );
        changed
    }

    /// Serialize the snippet back into TextMate snippet syntax (`toTextmateString`,
    /// VS Code 1.143.0 WB 2330003–2335427).
    pub fn to_textmate_string(&self) -> String {
        fn write_transform(t: &Transform, out: &mut String) {
            out.push('/');
            out.push_str(&t.regex.as_str().replace('/', r"\/"));
            out.push('/');
            for part in &t.format {
                match part {
                    FormatPart::Text(s) => out.push_str(&escape(s)),
                    FormatPart::Group {
                        index,
                        shorthand,
                        if_value,
                        else_value,
                    } => {
                        out.push_str("${");
                        out.push_str(&index.to_string());
                        if let Some(sh) = shorthand {
                            out.push_str(":/");
                            out.push_str(sh);
                        } else if let (Some(iv), Some(ev)) = (if_value, else_value) {
                            out.push_str(":?");
                            out.push_str(&escape(iv));
                            out.push(':');
                            out.push_str(&escape(ev));
                        } else if let Some(iv) = if_value {
                            out.push_str(":+");
                            out.push_str(&escape(iv));
                        } else if let Some(ev) = else_value {
                            out.push_str(":-");
                            out.push_str(&escape(ev));
                        }
                        out.push('}');
                    }
                }
            }
            out.push('/');
            if t.global {
                out.push('g');
            }
        }
        fn write_markers(markers: &[Marker], out: &mut String) {
            for m in markers {
                match m {
                    Marker::Text(t) => out.push_str(&escape(t)),
                    Marker::Placeholder(p) => {
                        if let Some(choice) = &p.choice {
                            out.push_str("${");
                            out.push_str(&p.index.to_string());
                            out.push('|');
                            for (i, c) in choice.iter().enumerate() {
                                if i > 0 {
                                    out.push(',');
                                }
                                for ch in c.chars() {
                                    if matches!(ch, ',' | '|' | '\\') {
                                        out.push('\\');
                                    }
                                    out.push(ch);
                                }
                            }
                            out.push('|');
                            if let Some(t) = &p.transform {
                                write_transform(t, out);
                            }
                            out.push('}');
                        } else if p.children.is_empty() && p.transform.is_none() {
                            out.push('$');
                            out.push_str(&p.index.to_string());
                        } else if p.children.is_empty() {
                            out.push_str("${");
                            out.push_str(&p.index.to_string());
                            if let Some(t) = &p.transform {
                                write_transform(t, out);
                            }
                            out.push('}');
                        } else {
                            out.push_str("${");
                            out.push_str(&p.index.to_string());
                            out.push(':');
                            write_markers(&p.children, out);
                            if let Some(t) = &p.transform {
                                write_transform(t, out);
                            }
                            out.push('}');
                        }
                    }
                    Marker::Variable(v) => {
                        out.push_str("${");
                        out.push_str(&v.name);
                        if !v.children.is_empty() {
                            out.push(':');
                            write_markers(&v.children, out);
                        }
                        if let Some(t) = &v.transform {
                            write_transform(t, out);
                        }
                        out.push('}');
                    }
                }
            }
        }
        let mut out = String::new();
        write_markers(&self.children, &mut out);
        out
    }
}

/// VS Code `FormatString._toKebabCase` (1.143.0 WB ~2332633, SV-02).
fn to_kebab_case(value: &str) -> String {
    static HAS_WORD: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"[\p{L}0-9]+").expect("valid"));
    if !HAS_WORD.is_match(value) {
        return value.to_string();
    }
    let trimmed = value.trim().trim_matches('_');
    static KEBAB_PARTS: std::sync::LazyLock<nv_regex::SearchRegex> = std::sync::LazyLock::new(
        || {
            nv_regex::SearchRegex::new(
                r"\p{Lu}{2,}(?=\p{Lu}\p{Ll}+[0-9]*|[\s_-]|$)|\p{Lu}?\p{Ll}+[0-9]*|\p{Lu}(?=\p{Lu}\p{Ll})|\p{Lu}(?=[\s_-]|$)|[0-9]+",
                false,
            )
            .expect("valid")
        },
    );
    let mut parts = Vec::new();
    let mut at = 0;
    let mut budget = nv_regex::Budget::new(std::time::Duration::from_millis(50));
    while at < trimmed.len() {
        let Some(m) = KEBAB_PARTS.find_at(trimmed, at, &mut budget) else {
            break;
        };
        if m.start == m.end {
            at = trimmed[at..]
                .chars()
                .next()
                .map_or(trimmed.len(), |c| at + c.len_utf8());
            continue;
        }
        parts.push(trimmed[m.start..m.end].to_lowercase());
        at = m.end;
    }
    if !parts.is_empty() {
        parts.join("-")
    } else {
        trimmed
            .split(|c: char| c.is_whitespace() || c == '_' || c == '-')
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
            .join("-")
    }
}

/// VS Code `FormatString._toSnakeCase` (1.143.0 WB ~2332692, SV-02).
fn to_snake_case(value: &str) -> String {
    static CAMEL_BOUNDARY: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"(\p{Ll})(\p{Lu})").expect("valid"));
    static SEP: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"[\s\-]+").expect("valid"));
    let s = CAMEL_BOUNDARY.replace_all(value, "${1}_${2}");
    SEP.replace_all(&s, "_").to_lowercase()
}

/// `SnippetParser.escape`: `text` inserted literally.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '$' | '}' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Dollar,
    Colon,
    Comma,
    CurlyOpen,
    CurlyClose,
    Backslash,
    Forwardslash,
    Pipe,
    Int,
    VariableName,
    Format,
    Plus,
    Dash,
    QuestionMark,
    Eof,
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: Kind,
    pos: usize,
    len: usize,
}

/// The scanner and parser in one (`Scanner`, `SnippetParser`), over bytes: every special
/// char is ASCII, so a token never splits a char.
struct Parser<'a> {
    value: &'a str,
    /// Tokens read so far, and the most allowed.
    steps: usize,
    max_steps: usize,
    transforms: usize,
    compiles: usize,
    pos: usize,
    token: Token,
    /// How many `parse` calls are open (placeholders and variables nested), and whether
    /// they went past [`MAX_NESTING`].
    depth: usize,
    overflow: bool,
}

fn special(b: u8) -> Option<Kind> {
    Some(match b {
        b'$' => Kind::Dollar,
        b':' => Kind::Colon,
        b',' => Kind::Comma,
        b'{' => Kind::CurlyOpen,
        b'}' => Kind::CurlyClose,
        b'\\' => Kind::Backslash,
        b'/' => Kind::Forwardslash,
        b'|' => Kind::Pipe,
        b'+' => Kind::Plus,
        b'-' => Kind::Dash,
        b'?' => Kind::QuestionMark,
        _ => return None,
    })
}

fn is_var(b: u8) -> bool {
    b == b'_' || b.is_ascii_alphabetic()
}

impl<'a> Parser<'a> {
    fn new(value: &'a str) -> Self {
        let mut p = Parser {
            value,
            steps: 0,
            max_steps: value.len() * STEPS_PER_BYTE + 1000,
            transforms: 0,
            compiles: 0,
            pos: 0,
            token: Token {
                kind: Kind::Eof,
                pos: 0,
                len: 0,
            },
            depth: 0,
            overflow: false,
        };
        p.token = p.next();
        p
    }

    fn next(&mut self) -> Token {
        let bytes = self.value.as_bytes();
        self.steps += 1;
        if self.steps > self.max_steps {
            // Out of steps: the rest reads as the end, and the parse is abandoned.
            self.overflow = true;
            self.pos = bytes.len();
        }
        let pos = self.pos;
        if pos >= bytes.len() {
            return Token {
                kind: Kind::Eof,
                pos,
                len: 0,
            };
        }
        let b = bytes[pos];
        let (kind, len) = if let Some(k) = special(b) {
            (k, 1)
        } else if b.is_ascii_digit() {
            let n = bytes[pos..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            (Kind::Int, n)
        } else if is_var(b) {
            let n = bytes[pos..]
                .iter()
                .take_while(|&&b| is_var(b) || b.is_ascii_digit())
                .count();
            (Kind::VariableName, n)
        } else {
            let n = 1 + bytes[pos + 1..]
                .iter()
                .take_while(|&&b| special(b).is_none() && !b.is_ascii_digit() && !is_var(b))
                .count();
            (Kind::Format, n)
        };
        self.pos += len;
        Token { kind, pos, len }
    }

    fn text_of(&self, t: Token) -> &'a str {
        &self.value[t.pos..t.pos + t.len]
    }

    /// `_accept(type)`.
    fn accept(&mut self, kind: Kind) -> bool {
        if self.token.kind == kind {
            self.token = self.next();
            true
        } else {
            false
        }
    }

    /// `_accept(type, true)`: the token's text (none at the end, which is `""` in VS Code).
    fn accept_text(&mut self, kind: Option<Kind>) -> Option<String> {
        if kind.is_none_or(|k| self.token.kind == k) {
            let text = self.text_of(self.token).to_string();
            self.token = self.next();
            (!text.is_empty()).then_some(text)
        } else {
            None
        }
    }

    fn back_to(&mut self, t: Token) -> bool {
        self.pos = t.pos + t.len;
        self.token = t;
        false
    }

    /// `_until(type)`: the text up to that token (escapes resolved), which is consumed.
    fn until(&mut self, kind: Kind) -> Option<String> {
        let start = self.token;
        while self.token.kind != kind {
            if self.token.kind == Kind::Eof {
                return None;
            }
            if self.token.kind == Kind::Backslash {
                let n = self.next();
                if !matches!(n.kind, Kind::Dollar | Kind::CurlyClose | Kind::Backslash) {
                    return None;
                }
            }
            self.token = self.next();
        }
        let raw = &self.value[start.pos..self.token.pos];
        let mut value = String::new();
        let mut chars = raw.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' && matches!(chars.peek(), Some('$' | '}' | '\\')) {
                value.push(chars.next().expect("peeked"));
            } else {
                value.push(c);
            }
        }
        self.token = self.next();
        (!value.is_empty()).then_some(value)
    }

    fn parse(&mut self, out: &mut Vec<Marker>) -> bool {
        if self.overflow || self.depth >= MAX_NESTING {
            self.overflow = true;
            return false;
        }
        self.depth += 1;
        let parsed = self.parse_element(out);
        self.depth -= 1;
        parsed
    }

    fn parse_element(&mut self, out: &mut Vec<Marker>) -> bool {
        self.parse_escaped(out)
            || self.parse_tabstop_or_variable_name(out)
            || self.parse_complex_placeholder(out)
            || self.parse_complex_variable(out)
            || self.parse_anything(out)
    }

    fn parse_escaped(&mut self, out: &mut Vec<Marker>) -> bool {
        let Some(backslash) = self.accept_text(Some(Kind::Backslash)) else {
            return false;
        };
        let value = self
            .accept_text(Some(Kind::Dollar))
            .or_else(|| self.accept_text(Some(Kind::CurlyClose)))
            .or_else(|| self.accept_text(Some(Kind::Backslash)))
            .unwrap_or(backslash);
        push(out, Marker::Text(value));
        true
    }

    fn parse_tabstop_or_variable_name(&mut self, out: &mut Vec<Marker>) -> bool {
        let t = self.token;
        if !self.accept(Kind::Dollar) {
            return self.back_to(t);
        }
        let Some(value) = self
            .accept_text(Some(Kind::VariableName))
            .or_else(|| self.accept_text(Some(Kind::Int)))
        else {
            return self.back_to(t);
        };
        let m = match value.parse::<u32>() {
            Ok(index) if value.bytes().all(|b| b.is_ascii_digit()) => {
                Marker::Placeholder(Placeholder {
                    index,
                    children: Vec::new(),
                    choice: None,
                    transform: None,
                })
            }
            _ if value.bytes().all(|b| b.is_ascii_digit()) => return self.back_to(t),
            _ => Marker::Variable(Variable {
                name: value,
                children: Vec::new(),
                transform: None,
            }),
        };
        push(out, m);
        true
    }

    fn parse_complex_placeholder(&mut self, out: &mut Vec<Marker>) -> bool {
        let t = self.token;
        if !(self.accept(Kind::Dollar) && self.accept(Kind::CurlyOpen)) {
            return self.back_to(t);
        }
        let Some(index_text) = self.accept_text(Some(Kind::Int)) else {
            return self.back_to(t);
        };
        let Ok(index) = index_text.parse::<u32>() else {
            return self.back_to(t);
        };
        let mut p = Placeholder {
            index,
            children: Vec::new(),
            choice: None,
            transform: None,
        };
        if self.accept(Kind::Colon) {
            loop {
                if self.accept(Kind::CurlyClose) {
                    push(out, Marker::Placeholder(p));
                    return true;
                }
                if self.parse(&mut p.children) {
                    continue;
                }
                push(out, Marker::Text(format!("${{{index_text}:")));
                for c in p.children {
                    push(out, c);
                }
                return true;
            }
        } else if p.index > 0 && self.accept(Kind::Pipe) {
            let mut options = Vec::new();
            loop {
                if let Some(option) = self.parse_choice_element() {
                    options.push(option);
                    if self.accept(Kind::Comma) {
                        continue;
                    }
                    if self.accept(Kind::Pipe) && self.accept(Kind::CurlyClose) {
                        p.choice = Some(options);
                        push(out, Marker::Placeholder(p));
                        return true;
                    }
                }
                return self.back_to(t);
            }
        } else if self.accept(Kind::Forwardslash) {
            match self.parse_transform() {
                Some(tr) => {
                    p.transform = Some(tr);
                    push(out, Marker::Placeholder(p));
                    true
                }
                None => self.back_to(t),
            }
        } else if self.accept(Kind::CurlyClose) {
            push(out, Marker::Placeholder(p));
            true
        } else {
            self.back_to(t)
        }
    }

    fn parse_choice_element(&mut self) -> Option<String> {
        let t = self.token;
        let mut values = String::new();
        loop {
            if matches!(self.token.kind, Kind::Comma | Kind::Pipe) {
                break;
            }
            let value = match self.accept_text(Some(Kind::Backslash)) {
                Some(b) => self
                    .accept_text(Some(Kind::Comma))
                    .or_else(|| self.accept_text(Some(Kind::Pipe)))
                    .or_else(|| self.accept_text(Some(Kind::Backslash)))
                    .unwrap_or(b),
                None => match self.accept_text(None) {
                    Some(v) => v,
                    None => {
                        self.back_to(t);
                        return None;
                    }
                },
            };
            values.push_str(&value);
        }
        if values.is_empty() {
            self.back_to(t);
            return None;
        }
        Some(values)
    }

    fn parse_complex_variable(&mut self, out: &mut Vec<Marker>) -> bool {
        let t = self.token;
        if !(self.accept(Kind::Dollar) && self.accept(Kind::CurlyOpen)) {
            return self.back_to(t);
        }
        let Some(name) = self.accept_text(Some(Kind::VariableName)) else {
            return self.back_to(t);
        };
        let mut v = Variable {
            name: name.clone(),
            children: Vec::new(),
            transform: None,
        };
        if self.accept(Kind::Colon) {
            loop {
                if self.accept(Kind::CurlyClose) {
                    push(out, Marker::Variable(v));
                    return true;
                }
                if self.parse(&mut v.children) {
                    continue;
                }
                push(out, Marker::Text(format!("${{{name}:")));
                for c in v.children {
                    push(out, c);
                }
                return true;
            }
        } else if self.accept(Kind::Forwardslash) {
            match self.parse_transform() {
                Some(tr) => {
                    v.transform = Some(tr);
                    push(out, Marker::Variable(v));
                    true
                }
                None => self.back_to(t),
            }
        } else if self.accept(Kind::CurlyClose) {
            push(out, Marker::Variable(v));
            true
        } else {
            self.back_to(t)
        }
    }

    fn parse_transform(&mut self) -> Option<Transform> {
        let mut regex = String::new();
        let mut flags = String::new();
        let mut format: Vec<FormatPart> = Vec::new();
        let push_text = |format: &mut Vec<FormatPart>, t: String| match format.last_mut() {
            Some(FormatPart::Text(last)) => last.push_str(&t),
            _ => format.push(FormatPart::Text(t)),
        };
        loop {
            if self.accept(Kind::Forwardslash) {
                break;
            }
            if let Some(b) = self.accept_text(Some(Kind::Backslash)) {
                regex.push_str(&self.accept_text(Some(Kind::Forwardslash)).unwrap_or(b));
                continue;
            }
            if self.token.kind != Kind::Eof {
                regex.push_str(&self.accept_text(None).unwrap_or_default());
                continue;
            }
            return None;
        }
        loop {
            if self.accept(Kind::Forwardslash) {
                break;
            }
            if let Some(b) = self.accept_text(Some(Kind::Backslash)) {
                let t = self
                    .accept_text(Some(Kind::Backslash))
                    .or_else(|| self.accept_text(Some(Kind::Forwardslash)))
                    .unwrap_or(b);
                push_text(&mut format, t);
                continue;
            }
            if let Some(part) = self.parse_format_string() {
                format.push(part);
                continue;
            }
            if self.token.kind != Kind::Eof {
                let t = self.text_of(self.token).to_string();
                self.token = self.next();
                push_text(&mut format, t);
                continue;
            }
            return None;
        }
        loop {
            if self.accept(Kind::CurlyClose) {
                break;
            }
            if self.token.kind != Kind::Eof {
                flags.push_str(&self.accept_text(None).unwrap_or_default());
                continue;
            }
            return None;
        }
        // JavaScript flags: `g` (every match), `i`, `m`, `s`; `u` and `y` have no
        // equivalent here and are ignored.
        let inline: String = flags
            .chars()
            .filter(|c| matches!(c, 'i' | 'm' | 's'))
            .collect();
        let pattern = if inline.is_empty() {
            regex
        } else {
            format!("(?{inline}){regex}")
        };
        // Only a transform that is going to be kept counts; compiling is what costs.
        self.compiles += 1;
        if self.transforms >= MAX_TRANSFORMS || self.compiles > MAX_COMPILES {
            self.overflow = true;
            return None;
        }
        // Refused as any transform that does not parse is: its text stays text.
        if pattern.len() > MAX_PATTERN {
            return None;
        }
        let regex = RegexBuilder::new(&pattern)
            .size_limit(REGEX_SIZE_LIMIT)
            .dfa_size_limit(REGEX_SIZE_LIMIT)
            .build()
            .ok()?;
        self.transforms += 1;
        Some(Transform {
            regex,
            global: flags.contains('g'),
            format,
        })
    }

    fn parse_format_string(&mut self) -> Option<FormatPart> {
        let t = self.token;
        if !self.accept(Kind::Dollar) {
            return None;
        }
        let complex = self.accept(Kind::CurlyOpen);
        let group = |index: usize, shorthand, if_value, else_value| FormatPart::Group {
            index,
            shorthand,
            if_value,
            else_value,
        };
        let Some(index) = self
            .accept_text(Some(Kind::Int))
            .and_then(|i| i.parse::<usize>().ok())
        else {
            self.back_to(t);
            return None;
        };
        if !complex || self.accept(Kind::CurlyClose) {
            return Some(group(index, None, None, None));
        }
        if !self.accept(Kind::Colon) {
            self.back_to(t);
            return None;
        }
        let part = if self.accept(Kind::Forwardslash) {
            match self.accept_text(Some(Kind::VariableName)) {
                Some(name) if self.accept(Kind::CurlyClose) => {
                    Some(group(index, Some(name), None, None))
                }
                _ => None,
            }
        } else if self.accept(Kind::Plus) {
            self.until(Kind::CurlyClose)
                .map(|v| group(index, None, Some(v), None))
        } else if self.accept(Kind::Dash) {
            self.until(Kind::CurlyClose)
                .map(|v| group(index, None, None, Some(v)))
        } else if self.accept(Kind::QuestionMark) {
            self.until(Kind::Colon).and_then(|i| {
                self.until(Kind::CurlyClose)
                    .map(|e| group(index, None, Some(i), Some(e)))
            })
        } else {
            self.until(Kind::CurlyClose)
                .map(|v| group(index, None, None, Some(v)))
        };
        if part.is_none() {
            self.back_to(t);
        }
        part
    }

    fn parse_anything(&mut self, out: &mut Vec<Marker>) -> bool {
        if self.token.kind == Kind::Eof {
            return false;
        }
        push(out, Marker::Text(self.text_of(self.token).to_string()));
        self.token = self.next();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A transform whose every string field is `n` bytes long.
    fn transform(n: usize) -> Transform {
        Transform {
            regex: Regex::new(&"a".repeat(n)).unwrap(),
            global: false,
            format: vec![
                FormatPart::Text("t".repeat(n)),
                FormatPart::Group {
                    index: 1,
                    shorthand: Some("s".repeat(n)),
                    if_value: Some("i".repeat(n)),
                    else_value: Some("e".repeat(n)),
                },
            ],
        }
    }

    /// Every kind of node, and every field of it that owns a string, is in its weight. A
    /// new kind or field does not compile in `weight` until it is named there; this pins
    /// that the ones named count their whole length.
    #[test]
    fn a_copy_of_every_kind_of_node_is_charged_its_whole_length() {
        const N: usize = 10_000;
        let kinds = [
            (Marker::Text("x".repeat(N)), N),
            (
                Marker::Placeholder(Placeholder {
                    index: 1,
                    children: Vec::new(),
                    choice: Some(vec!["o".repeat(N), "p".repeat(N)]),
                    transform: None,
                }),
                2 * N,
            ),
            (
                Marker::Placeholder(Placeholder {
                    index: 1,
                    children: Vec::new(),
                    choice: None,
                    transform: Some(transform(N)),
                }),
                5 * N,
            ),
            (
                Marker::Variable(Variable {
                    name: "V".repeat(N),
                    children: Vec::new(),
                    transform: Some(transform(N)),
                }),
                6 * N,
            ),
            (
                Marker::Placeholder(Placeholder {
                    index: 1,
                    children: vec![Marker::Variable(Variable {
                        name: "V".repeat(N),
                        children: vec![Marker::Text("x".repeat(N))],
                        transform: None,
                    })],
                    choice: None,
                    transform: None,
                }),
                2 * N,
            ),
        ];
        for (marker, at_least) in kinds {
            let (markers, bytes) = marker.weight();
            assert!(markers >= 1);
            assert!(bytes >= at_least, "{marker:?}: {bytes} < {at_least}");
        }
    }
}
