//! Language injections (Markdown fenced code & front matter, HTML `<script>`/`<style>`).
use crate::budget::TREE_BYTES_PER_TEXT_BYTE;
use crate::{HighlightId, Language, LanguageRegistry, background};
use nv_text::Rope;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
    time::Duration,
};
use tree_sitter::{Node, Point, QueryCursor, StreamingIterator, Tree};

/// Maximum injection layers built during one paint frame (R2).
pub const MAX_INJECTIONS: usize = 64;
/// Maximum included bytes for one injected region; larger content is skipped.
pub const MAX_INJECTION_BYTES: usize = 256 * 1024;
/// Maximum injection nesting depth (e.g. markdown -> html -> javascript = 2).
pub const MAX_INJECTION_DEPTH: usize = 2;
/// Per-frame time budget shared across all `highlights` calls of one paint (R2).
pub const INJECTION_BUDGET: Duration = Duration::from_millis(8);
/// Maximum cached injection layers per document (R3).
pub const MAX_CACHED_LAYERS: usize = 256;
/// Maximum total included text bytes across cached layers per document (R3).
pub const MAX_CACHED_INJECTION_BYTES: usize = 8 * 1024 * 1024;
/// Layer trees covering at least this many text bytes are freed on the drop thread (R1).
pub(crate) const LAYER_OFF_THREAD_DROP_BYTES: usize = 64 * 1024;

/// VS Code's Markdown fenced-code language names (`fenced_code_block_*` in
/// `extensions/markdown-basics/syntaxes/markdown.tmLanguage.json`) mapped to a built-in
/// registry id.
pub fn fence_language(info: &str) -> Option<&'static str> {
    let s = info.trim_start();
    if s.is_empty() {
        return None;
    }

    // Pandoc `{.lang ...}` forms in exact bundle order (`markdown.tmLanguage.json`).
    if let Some(after_prefix) = s.strip_prefix("{.") {
        let close = after_prefix.find('}')?;
        let tail = &after_prefix[close + 1..];
        if !tail.is_empty() {
            let first = tail.chars().next()?;
            if !(first.is_whitespace() || matches!(first, ':' | ',' | '{' | '?'))
                || tail.contains('`')
            {
                return None;
            }
        }
        let inner = &after_prefix[..close];
        // T23-02: `fenced_code_block_r` (8th in bundle order) has `\{\.r.+?\}` under `(?i:`,
        // so `{.rust x}`, `{.rs x}`, and `{.ruby x}` all match R (no editor grammar) -> None.
        if inner.len() >= 2 && inner.as_bytes()[0].eq_ignore_ascii_case(&b'r') {
            return None;
        }
        if inner.len() >= 3 && inner[..2].eq_ignore_ascii_case("js") {
            return Some("javascript");
        }
        if inner.len() >= 7 && inner[..6].eq_ignore_ascii_case("python") {
            return Some("python");
        }
        if inner.len() >= 6 && inner[..5].eq_ignore_ascii_case("julia") {
            return None;
        }
        if inner.len() >= 5 && inner[..4].eq_ignore_ascii_case("bash") {
            return Some("shellscript");
        }
        return None;
    }

    let delim = s
        .char_indices()
        .find(|&(_, ch)| ch.is_whitespace() || matches!(ch, ':' | ',' | '{' | '?'))
        .map_or(s.len(), |(i, _)| i);
    let name = &s[..delim];
    let tail = &s[delim..];
    if name.is_empty() || tail.contains('`') {
        return None;
    }

    match name.to_ascii_lowercase().as_str() {
        // Ordered to match `markdown.tmLanguage.json` repository (`c` precedes `objc`, so `h` -> `c`).
        "css" | "css.erb" => Some("css"),
        "html" | "htm" | "shtml" | "xhtml" | "inc" | "tmpl" | "tpl" => Some("html"),
        "java" | "bsh" => Some("java"),
        "ruby" | "rb" | "rbx" | "rjs" | "rakefile" | "rake" | "cgi" | "fcgi" | "gemspec"
        | "irbrc" | "capfile" | "ru" | "prawn" | "cheffile" | "gemfile" | "guardfile"
        | "hobofile" | "vagrantfile" | "appraisals" | "rantfile" | "berksfile"
        | "berksfile.lock" | "thorfile" | "puppetfile" => Some("ruby"),
        "xml" | "xsd" | "tld" | "jsp" | "pt" | "cpt" | "dtml" | "rss" | "opml" => Some("xml"),
        "yaml" | "yml" => Some("yaml"),
        "c" | "h" => Some("c"),
        "cpp" | "c++" | "cxx" => Some("cpp"),
        "go" | "golang" => Some("go"),
        "js" | "jsx" | "javascript" | "es6" | "mjs" | "cjs" | "dataviewjs" => Some("javascript"),
        "json"
        | "json5"
        | "sublime-settings"
        | "sublime-menu"
        | "sublime-keymap"
        | "sublime-mousemap"
        | "sublime-theme"
        | "sublime-build"
        | "sublime-project"
        | "sublime-completions"
        | "jsonc" => Some("json"),
        "python" | "py" | "py3" | "rpy" | "pyw" | "cpy" | "sconstruct" | "sconscript" | "gyp"
        | "gypi" => Some("python"),
        "rust" | "rs" => Some("rust"),
        "shell" | "sh" | "bash" | "zsh" | "bashrc" | "bash_profile" | "bash_login" | "profile"
        | "bash_logout" | ".textmate_init" => Some("shellscript"),
        "typescript" | "ts" => Some("typescript"),
        "tsx" => Some("typescriptreact"),
        "markdown" | "md" => Some("markdown"),
        _ => None,
    }
}

/// VS Code's `<script>` language (`tags-valid` `<script>` rules in
/// `extensions/html/syntaxes/html.tmLanguage.json`): `"javascript"`, `"html"`, or `None`.
pub fn script_language(start_tag: &str) -> Option<&'static str> {
    let s = start_tag.trim_start();
    let bytes = s.as_bytes();
    if bytes.len() < 7 || bytes[0] != b'<' || !s[1..7].eq_ignore_ascii_case("script") {
        return None;
    }
    let mut i = 7;
    match bytes.get(i) {
        Some(b'>') => return Some("javascript"),
        Some(b'/') => return Some("javascript"),
        Some(b) if b.is_ascii_whitespace() => {}
        _ => return None,
    }

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'>' {
            return Some("javascript");
        }
        if bytes[i] == b'/' {
            i += 1;
            continue;
        }

        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'=' | b'>' | b'/' | b'"' | b'\'')
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = &s[name_start..i];
        let after_name = i;

        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }

        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let (val, was_quoted) = if i < bytes.len() && matches!(bytes[i], b'"' | b'\'') {
                let q = bytes[i];
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let val = &s[v_start..i];
                if i < bytes.len() && bytes[i] == q {
                    i += 1;
                }
                (val, true)
            } else {
                let v_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                (&s[v_start..i], false)
            };

            if name.eq_ignore_ascii_case("type") {
                if is_js_script_type(val, was_quoted) {
                    // T23-07: a JS-valued `type` does not terminate the attribute scan; a
                    // subsequent non-JS `type` still decides.
                    continue;
                }
                if is_html_script_type(val) {
                    return Some("html");
                }
                return None;
            }
        } else if name.eq_ignore_ascii_case("type") {
            // T23-06: `html.tmLanguage.json` ends the JS scan on `type(?=[\s=])`. A bare
            // `<script type>` is followed by `>`, so it is consumed as a plain attribute
            // (javascript), whereas `<script type >` and `<script type async>` end the scan
            // and fall through to `source.unknown` (None).
            if bytes
                .get(after_name)
                .is_some_and(|b| b.is_ascii_whitespace())
            {
                return None;
            }
        }
    }

    Some("javascript")
}

/// First token of a `<script type=...>` value up to `[\s"'>]` (T23-07 prefix rule).
fn script_type_token(val: &str) -> &str {
    let end = val
        .bytes()
        .position(|b| b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b'>'))
        .unwrap_or(val.len());
    &val[..end]
}

fn is_js_script_type(val: &str, was_quoted: bool) -> bool {
    if val.is_empty() {
        return was_quoted;
    }
    matches!(
        script_type_token(val).to_ascii_lowercase().as_str(),
        "text/javascript"
            | "text/javascript1.0"
            | "text/javascript1.1"
            | "text/javascript1.2"
            | "text/javascript1.3"
            | "text/javascript1.4"
            | "text/javascript1.5"
            | "text/x-javascript"
            | "text/jscript"
            | "text/livescript"
            | "text/ecmascript"
            | "text/x-ecmascript"
            | "text/babel"
            | "application/javascript"
            | "application/x-javascript"
            | "application/ecmascript"
            | "application/x-ecmascript"
            | "module"
    )
}

fn is_html_script_type(val: &str) -> bool {
    matches!(
        script_type_token(val).to_ascii_lowercase().as_str(),
        "text/x-handlebars"
            | "text/template"
            | "text/x-template"
            | "text/x-handlebars-template"
            | "text/ng-template"
            | "text/html"
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct LayerKey {
    pub depth: usize,
    pub start: usize,
    pub end: usize,
    pub lang_id: &'static str,
}

pub(crate) struct CachedLayer {
    pub language: Arc<Language>,
    pub included: Vec<tree_sitter::Range>,
    /// Total text bytes across `included`.
    pub included_bytes: usize,
    /// `Some(tree)` on success, `None` when failed (grammar/range error, or frame-timeout
    /// retries exhausted up to `MAX_LAYER_TIMEOUT_ATTEMPTS` until the text changes).
    pub tree: Option<Tree>,
    /// Monotonic stamp for R3 LRU eviction.
    pub last_used: u64,
}

/// One candidate injection region discovered by running a host's `InjectionQuery`.
pub(crate) struct Region {
    pub key: LayerKey,
    pub language: Arc<Language>,
    pub included: Vec<tree_sitter::Range>,
    pub included_bytes: usize,
}

/// LRU-capped, budget-accounted cache of injected syntax trees for one document (R1, R3).
#[derive(Default)]
pub(crate) struct LayerCache {
    entries: HashMap<LayerKey, CachedLayer>,
    /// Sum of `included_bytes * TREE_BYTES_PER_TEXT_BYTE` for entries with `tree.is_some()`.
    total_tree_bytes: usize,
    /// Sum of `included_bytes` for entries with `tree.is_some()`.
    total_included_bytes: usize,
    access_seq: u64,
    /// Consecutive frame-slice timeouts per layer key at the current text version; pruned on
    /// the same key lifecycle as `entries` (`clear`, `invalidate_from`, `prune_stale`).
    timeout_attempts: HashMap<LayerKey, u32>,
}

impl LayerCache {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn total_tree_bytes(&self) -> usize {
        self.total_tree_bytes
    }

    pub fn total_included_bytes(&self) -> usize {
        self.total_included_bytes
    }

    fn next_stamp(&mut self) -> u64 {
        self.access_seq = self.access_seq.wrapping_add(1);
        self.access_seq
    }

    fn discard_layer(&mut self, layer: CachedLayer) {
        if let Some(tree) = layer.tree {
            self.total_included_bytes = self
                .total_included_bytes
                .saturating_sub(layer.included_bytes);
            self.total_tree_bytes = self
                .total_tree_bytes
                .saturating_sub(layer.included_bytes * TREE_BYTES_PER_TEXT_BYTE);
            background::discard_tree_if_over(
                tree,
                layer.included_bytes,
                LAYER_OFF_THREAD_DROP_BYTES,
            );
        }
    }

    pub fn clear(&mut self) {
        let old = std::mem::take(&mut self.entries);
        for (_, layer) in old {
            self.discard_layer(layer);
        }
        self.total_tree_bytes = 0;
        self.total_included_bytes = 0;
        self.timeout_attempts.clear();
    }

    /// Drops every cached layer whose content ends after `floor`.
    pub fn invalidate_from(&mut self, floor: usize) {
        let doomed: Vec<LayerKey> = self
            .entries
            .keys()
            .filter(|k| k.end > floor)
            .cloned()
            .collect();
        for k in doomed {
            if let Some(layer) = self.entries.remove(&k) {
                self.discard_layer(layer);
            }
        }
        self.timeout_attempts.retain(|k, _| k.end <= floor);
    }

    pub fn timeout_attempts(&self, key: &LayerKey) -> u32 {
        self.timeout_attempts.get(key).copied().unwrap_or(0)
    }

    pub fn record_timeout_attempt(&mut self, key: &LayerKey) -> u32 {
        let n = self.timeout_attempts.entry(key.clone()).or_insert(0);
        *n = n.saturating_add(1);
        *n
    }

    /// Drops cached layers at `depth` overlapping `query_range` that the query did not produce (R3).
    pub fn prune_stale(
        &mut self,
        depth: usize,
        query_range: Range<usize>,
        live_keys: &HashSet<LayerKey>,
    ) {
        let stale: Vec<LayerKey> = self
            .entries
            .keys()
            .filter(|k| {
                k.depth == depth
                    && k.start < query_range.end
                    && k.end > query_range.start
                    && !live_keys.contains(*k)
            })
            .cloned()
            .collect();
        for k in stale {
            if let Some(layer) = self.entries.remove(&k) {
                self.discard_layer(layer);
            }
        }
        self.timeout_attempts.retain(|k, _| {
            !(k.depth == depth
                && k.start < query_range.end
                && k.end > query_range.start
                && !live_keys.contains(k))
        });
    }

    pub fn get_mut(&mut self, key: &LayerKey) -> Option<&mut CachedLayer> {
        let stamp = self.next_stamp();
        let entry = self.entries.get_mut(key)?;
        entry.last_used = stamp;
        Some(entry)
    }

    pub fn get(&self, key: &LayerKey) -> Option<&CachedLayer> {
        self.entries.get(key)
    }

    pub fn insert(&mut self, key: LayerKey, mut layer: CachedLayer) {
        if let Some(prev) = self.entries.remove(&key) {
            self.discard_layer(prev);
        }
        layer.last_used = self.next_stamp();
        if layer.tree.is_some() {
            self.total_included_bytes = self
                .total_included_bytes
                .saturating_add(layer.included_bytes);
            self.total_tree_bytes = self
                .total_tree_bytes
                .saturating_add(layer.included_bytes * TREE_BYTES_PER_TEXT_BYTE);
        }
        self.entries.insert(key.clone(), layer);

        // Enforce R3 LRU caps (count and included bytes).
        while self.entries.len() > MAX_CACHED_LAYERS
            || self.total_included_bytes > MAX_CACHED_INJECTION_BYTES
        {
            let victim = self
                .entries
                .iter()
                .filter(|(k, _)| *k != &key)
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone());
            let Some(victim) = victim else { break };
            if let Some(removed) = self.entries.remove(&victim) {
                self.discard_layer(removed);
            }
        }
    }
}

fn byte_to_point(rope: &Rope, byte: usize) -> Point {
    let byte = byte.min(rope.len_bytes());
    let row = rope.byte_to_line(byte);
    let col = byte.saturating_sub(rope.line_to_byte(row));
    Point { row, column: col }
}

fn make_ts_range(rope: &Rope, start: usize, end: usize) -> tree_sitter::Range {
    tree_sitter::Range {
        start_byte: start,
        end_byte: end,
        start_point: byte_to_point(rope, start),
        end_point: byte_to_point(rope, end),
    }
}

/// Computes the included ranges for an `@injection.content` node:
/// - `minus_metadata` (YAML front matter): inner lines only, excluding opening and closing `---`
///   delimiter lines (T23-09).
/// - All other content nodes: node range minus its direct children's ranges (skipping
///   `block_continuation` `> ` / list indentation prefixes).
fn included_ranges(rope: &Rope, content: Node<'_>) -> (Vec<tree_sitter::Range>, usize) {
    let node_start = content.start_byte();
    let node_end = content.end_byte();
    if node_start >= node_end {
        return (Vec::new(), 0);
    }

    if content.kind() == "minus_metadata" {
        let text = rope.slice(node_start..node_end).to_string();
        let Some(first_nl) = text.find('\n') else {
            return (Vec::new(), 0);
        };
        let inner_start = node_start + first_nl + 1;
        let trimmed = text.trim_end_matches(['\n', '\r']);
        let Some(last_nl) = trimmed.rfind('\n') else {
            return (Vec::new(), 0);
        };
        let inner_end = node_start + last_nl + 1;
        if inner_start >= inner_end {
            return (Vec::new(), 0);
        }
        return (
            vec![make_ts_range(rope, inner_start, inner_end)],
            inner_end - inner_start,
        );
    }

    let mut ranges = Vec::new();
    let mut total = 0usize;
    let mut pos = node_start;
    let mut cursor = content.walk();
    for child in content.named_children(&mut cursor) {
        let cs = child.start_byte();
        let ce = child.end_byte();
        if cs > pos {
            ranges.push(make_ts_range(rope, pos, cs));
            total += cs - pos;
        }
        pos = pos.max(ce);
    }
    if pos < node_end {
        ranges.push(make_ts_range(rope, pos, node_end));
        total += node_end - pos;
    }
    (ranges, total)
}

/// Runs `host_lang`'s injection query over `host_tree` restricted to `query_range` and returns
/// resolved, bounded regions sorted in document order.
pub(crate) fn extract_regions(
    rope: &Rope,
    host_tree: &Tree,
    host_lang: &Language,
    depth: usize,
    query_range: Range<usize>,
) -> Vec<Region> {
    if depth > MAX_INJECTION_DEPTH || query_range.is_empty() {
        return Vec::new();
    }
    let Ok(Some(iq)) = host_lang.injection_query() else {
        return Vec::new();
    };
    let Some(content_ix) = iq.content_capture else {
        return Vec::new();
    };

    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(query_range.clone());
    let mut matches = cursor.matches(&iq.query, host_tree.root_node(), |node: Node| {
        rope.byte_chunks(node.byte_range())
    });

    let mut regions = Vec::new();
    let mut seen: HashSet<LayerKey> = HashSet::new();
    while let Some(m) = matches.next() {
        let mut content_node: Option<Node> = None;
        let mut info_node: Option<Node> = None;
        let mut tag_node: Option<Node> = None;
        for cap in m.captures() {
            if cap.index == content_ix {
                content_node = Some(cap.node);
            } else if Some(cap.index) == iq.info_capture {
                info_node = Some(cap.node);
            } else if Some(cap.index) == iq.tag_capture {
                tag_node = Some(cap.node);
            }
        }
        let Some(content) = content_node else {
            continue;
        };
        if content.end_byte() <= query_range.start || content.start_byte() >= query_range.end {
            continue;
        }

        let resolved_id: Option<&str> = if let Some(info) = info_node {
            let text = rope.slice(info.byte_range()).to_string();
            fence_language(&text)
        } else if let Some(tag) = tag_node {
            let text = rope.slice(tag.byte_range()).to_string();
            script_language(&text)
        } else {
            iq.pattern_languages
                .get(m.pattern_index)
                .and_then(|s| s.as_deref())
        };
        let Some(lang_id) = resolved_id else {
            continue;
        };
        let Some(language) = LanguageRegistry::builtin_language(lang_id) else {
            continue;
        };

        let (included, included_bytes) = included_ranges(rope, content);
        if included.is_empty() || included_bytes == 0 || included_bytes > MAX_INJECTION_BYTES {
            continue;
        }
        let start = included[0].start_byte;
        let end = included[included.len() - 1].end_byte;
        if end <= query_range.start || start >= query_range.end {
            continue;
        }
        let key = LayerKey {
            depth,
            start,
            end,
            lang_id: language.config.id,
        };
        if seen.insert(key.clone()) {
            regions.push(Region {
                key,
                language,
                included,
                included_bytes,
            });
        }
    }

    regions.sort_by_key(|r| (r.key.start, r.key.end));
    regions
}

/// Cuts away `cutouts` from `host` spans, merges in `injected` spans, and returns sorted,
/// non-overlapping spans with adjacent identical `HighlightId`s coalesced.
pub(crate) fn overlay_spans(
    host: Vec<(Range<usize>, HighlightId)>,
    mut cutouts: Vec<Range<usize>>,
    injected: Vec<(Range<usize>, HighlightId)>,
) -> Vec<(Range<usize>, HighlightId)> {
    if cutouts.is_empty() && injected.is_empty() {
        return host;
    }

    // Sort and coalesce cutouts.
    cutouts.sort_by_key(|r| (r.start, r.end));
    let mut merged_cuts: Vec<Range<usize>> = Vec::with_capacity(cutouts.len());
    for r in cutouts {
        if r.is_empty() {
            continue;
        }
        if let Some(last) = merged_cuts.last_mut()
            && r.start <= last.end
        {
            last.end = last.end.max(r.end);
        } else {
            merged_cuts.push(r);
        }
    }

    // Subtract merged_cuts from host spans.
    let mut combined: Vec<(Range<usize>, HighlightId)> =
        Vec::with_capacity(host.len() + injected.len());
    let mut ci = 0usize;
    for (span, id) in host {
        let mut s = span.start;
        let e = span.end;
        while ci < merged_cuts.len() && merged_cuts[ci].end <= s {
            ci += 1;
        }
        let mut j = ci;
        while j < merged_cuts.len() && merged_cuts[j].start < e {
            let cut = &merged_cuts[j];
            if cut.start > s {
                combined.push((s..cut.start, id));
            }
            s = s.max(cut.end);
            if s >= e {
                break;
            }
            j += 1;
        }
        if s < e {
            combined.push((s..e, id));
        }
    }

    combined.extend(injected);
    combined.sort_by_key(|(r, _)| (r.start, r.end));

    let mut out: Vec<(Range<usize>, HighlightId)> = Vec::with_capacity(combined.len());
    for (r, id) in combined {
        if r.is_empty() {
            continue;
        }
        if let Some((prev_r, prev_id)) = out.last_mut() {
            if *prev_id == id && prev_r.end == r.start {
                prev_r.end = r.end;
                continue;
            }
            if r.start < prev_r.end {
                let start = prev_r.end;
                if r.end > start {
                    out.push((start..r.end, id));
                }
                continue;
            }
        }
        out.push((r, id));
    }
    out
}
