//! The Settings editor's model, without a view: the query syntax, the rows a query lists, the
//! table of contents and the titles. Mirrors VS Code 1.140.0's `SettingsEditor2`,
//! `settingsLayout` (`gEt`, WB offset ~8217927) and `settingsTreeModels`; only the settings
//! notvscode reads (`implemented.txt`) are listed.
use crate::{
    SettingsStore, is_application_scoped,
    schema::{self, SettingSpec},
};
use serde_json::Value;
use std::{collections::HashMap, sync::OnceLock};

const LAYOUT: &str = include_str!("../data/settings_layout.json");

/// nls 21367: the title of the filter that lists the settings an untrusted workspace ignores.
pub const UNTRUSTED_FILTER_TITLE: &str = "Show untrusted workspace settings";
/// The id of the Commonly Used block (`rxr` in the bundle).
pub const COMMONLY_USED: &str = "commonlyUsed";
/// The group of settings no layout glob claims.
pub const OTHER: &str = "other";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    User,
    Workspace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Filter {
    /// `@modified`: the settings set in the scope being viewed.
    Modified,
    /// `@id:a.b,c.d`: exactly these keys.
    Id(String),
    /// `@tag:name`: settings carrying the tag.
    Tag(String),
    /// `@ext:id`: settings of an extension (notvscode has none, so it matches nothing).
    Ext(String),
    /// `@feature:name`: the settings of a group whose id ends in `name`, or whose key starts
    /// with `name.`.
    Feature(String),
    /// `@lang:id`: the language-overridable settings (the ones `"[id]": {}` may hold).
    Lang(String),
    /// The restricted settings an untrusted workspace ignores (`@untrusted`; the bundle's
    /// `settings.filterUntrusted` toggle, [`UNTRUSTED_FILTER_TITLE`]).
    Untrusted,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub filters: Vec<Filter>,
}

impl Query {
    /// No text and no filter: the unfiltered view with Commonly Used on top.
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.filters.is_empty()
    }
}

/// `@modified @tag:x some text` -> filters plus the remaining words. A token that is not a
/// filter (`@unknown:x`) stays text.
pub fn parse_query(input: &str) -> Query {
    let mut filters = Vec::new();
    let mut words = Vec::new();
    for token in input.split_whitespace() {
        match parse_filter(token) {
            Some(f) => filters.push(f),
            None => words.push(token),
        }
    }
    Query {
        text: words.join(" "),
        filters,
    }
}

fn parse_filter(token: &str) -> Option<Filter> {
    let rest = token.strip_prefix('@')?;
    match rest {
        "modified" => return Some(Filter::Modified),
        "untrusted" => return Some(Filter::Untrusted),
        _ => {}
    }
    let (name, arg) = rest.split_once(':')?;
    if arg.is_empty() {
        return None;
    }
    let arg = arg.to_string();
    Some(match name {
        "id" => Filter::Id(arg),
        "tag" => Filter::Tag(arg),
        "ext" => Filter::Ext(arg),
        "feature" => Filter::Feature(arg),
        "lang" => Filter::Lang(arg),
        _ => return None,
    })
}

/// `(category, label)` of a setting: `workbench.editor.showTabs` is
/// `("Workbench › Editor", "Show Tabs")` (the bundle's `wordifyKey`, `nso`).
pub fn display_title(key: &str) -> (String, String) {
    let words = wordify(key);
    match words.rfind(" › ") {
        Some(at) => (
            words[..at].to_string(),
            words[at + " › ".len()..].to_string(),
        ),
        None => (String::new(), words),
    }
}

fn wordify(key: &str) -> String {
    // `.x` -> ` › X`
    let mut s = String::with_capacity(key.len() + 8);
    let mut chars = key.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('.', Some(n)) if n.is_ascii_lowercase() || n.is_ascii_digit() => {
                s.push_str(" › ");
                s.push(n.to_ascii_uppercase());
                chars.next();
            }
            _ => s.push(c),
        }
    }
    // `aB` -> `a B`, `ABc` -> `A Bc`
    let v: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(v.len() + 8);
    for (i, &c) in v.iter().enumerate() {
        if i > 0 && c.is_ascii_uppercase() {
            let p = v[i - 1];
            let next_lower = v.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if p.is_ascii_lowercase()
                || p.is_ascii_digit()
                || (p.is_ascii_uppercase() && next_lower)
            {
                out.push(' ');
            }
        }
        out.push(c);
    }
    let mut chars = out.chars();
    let titled: String = match chars.next() {
        Some(f) => f.to_uppercase().chain(chars).collect(),
        None => return out,
    };
    titled
        .split(' ')
        .map(|w| match w.to_ascii_lowercase().as_str() {
            "css" | "html" | "scss" | "less" | "json" | "js" | "ts" | "ie" | "id" | "php"
            | "scm" => w.to_ascii_uppercase(),
            "powershell" => "PowerShell".into(),
            "javascript" => "JavaScript".into(),
            "typescript" => "TypeScript".into(),
            "github" => "GitHub".into(),
            "ocaml" => "OCaml".into(),
            "jetbrains" => "JetBrains".into(),
            "resharper" => "ReSharper".into(),
            _ => w.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Debug)]
pub struct Row {
    pub spec: &'static SettingSpec,
    pub category: String,
    pub label: String,
    /// The value the viewed scope shows: its own value when set, else the effective one.
    pub value: Value,
    /// The viewed scope's file sets this key.
    pub modified: bool,
    /// The other scope's file sets this key ("Modified elsewhere" / "Also modified in").
    pub modified_elsewhere: Option<Scope>,
    /// A restricted setting on the Workspace tab while the workspace is untrusted (WB 8242251).
    pub requires_trust: bool,
    /// "Default value changed": notvscode keeps no history of defaults, so never set.
    pub is_default_changed: bool,
    /// The TOC group id the row belongs to; [`COMMONLY_USED`] for the leading block.
    pub group: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocNode {
    pub id: String,
    pub label: String,
    /// Rows in this group and its children for the current query.
    pub count: usize,
    pub children: Vec<TocNode>,
}

struct Group {
    id: String,
    label: String,
    globs: Vec<String>,
    parent: Option<usize>,
}

struct Layout {
    /// Pre-order: a group before its children.
    groups: Vec<Group>,
    common: Vec<String>,
    /// key -> index into `groups`, for the implemented settings.
    assignment: HashMap<&'static str, usize>,
    /// Implemented specs in layout order (a group's own settings, then its children's).
    ordered: Vec<&'static SettingSpec>,
    other: usize,
}

fn layout() -> &'static Layout {
    static ONCE: OnceLock<Layout> = OnceLock::new();
    ONCE.get_or_init(build_layout)
}

fn build_layout() -> Layout {
    let root: Value = serde_json::from_str(LAYOUT).unwrap_or_else(|e| {
        tracing::error!(%e, "settings_layout.json does not parse");
        Value::Null
    });
    let mut groups = Vec::new();
    fn add(groups: &mut Vec<Group>, node: &Value, parent: Option<usize>) {
        let at = groups.len();
        groups.push(Group {
            id: node["id"].as_str().unwrap_or("").to_string(),
            label: node["label"].as_str().unwrap_or("").to_string(),
            globs: node["settings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|g| g.as_str().map(str::to_lowercase))
                .collect(),
            parent,
        });
        for child in node["children"].as_array().into_iter().flatten() {
            add(groups, child, Some(at));
        }
    }
    for node in root["groups"].as_array().into_iter().flatten() {
        add(&mut groups, node, None);
    }
    let other = groups.len();
    groups.push(Group {
        id: OTHER.into(),
        label: "Other".into(),
        globs: Vec::new(),
        parent: None,
    });
    let common = root["commonlyUsed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|k| k.as_str().map(str::to_string))
        .collect();

    // Children claim before their parent, so `editor.*` only takes what the more specific
    // groups left; siblings claim in order.
    let children_of = |i: usize| -> Vec<usize> {
        (0..groups.len())
            .filter(|&c| groups[c].parent == Some(i))
            .collect()
    };
    let specs: Vec<&'static SettingSpec> = schema::implemented().collect();
    let mut assignment: HashMap<&'static str, usize> = HashMap::new();
    fn claim(
        i: usize,
        groups: &[Group],
        children_of: &dyn Fn(usize) -> Vec<usize>,
        specs: &[&'static SettingSpec],
        assignment: &mut HashMap<&'static str, usize>,
    ) {
        for c in children_of(i) {
            claim(c, groups, children_of, specs, assignment);
        }
        for spec in specs {
            if !assignment.contains_key(spec.key.as_str())
                && groups[i].globs.iter().any(|g| glob(g, &spec.key))
            {
                assignment.insert(spec.key.as_str(), i);
            }
        }
    }
    for i in (0..groups.len()).filter(|&i| groups[i].parent.is_none()) {
        claim(i, &groups, &children_of, &specs, &mut assignment);
    }
    for spec in &specs {
        assignment.entry(spec.key.as_str()).or_insert(other);
    }
    // Pre-order group order, schema order inside a group.
    let mut ordered = Vec::with_capacity(specs.len());
    for g in 0..groups.len() {
        ordered.extend(specs.iter().filter(|s| assignment[s.key.as_str()] == g));
    }
    Layout {
        groups,
        common,
        assignment,
        ordered,
        other,
    }
}

/// `*` matches any run of characters; the rest is compared case-insensitively. The pattern
/// is already lower case.
fn glob(pattern: &str, key: &str) -> bool {
    let key = key.to_lowercase();
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == key;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !key.starts_with(first) || key.len() < first.len() + last.len() || !key.ends_with(last) {
        return false;
    }
    let mut at = first.len();
    let end = key.len() - last.len();
    for mid in &parts[1..parts.len() - 1] {
        match key[at..end].find(mid) {
            Some(i) => at += i + mid.len(),
            None => return false,
        }
    }
    true
}

/// The groups from the top of the table of contents down to group `id`: `(id, label)` each.
/// Commonly Used is a group of its own; an unknown id is an empty path.
pub fn group_path(id: &str) -> Vec<(String, String)> {
    if id == COMMONLY_USED {
        return vec![(COMMONLY_USED.into(), "Commonly Used".into())];
    }
    let layout = layout();
    let Some(mut at) = layout.groups.iter().position(|g| g.id == id) else {
        return Vec::new();
    };
    let mut path = Vec::new();
    loop {
        let g = &layout.groups[at];
        path.push((g.id.clone(), g.label.clone()));
        match g.parent {
            Some(p) => at = p,
            None => break,
        }
    }
    path.reverse();
    path
}

pub struct SettingsModel<'a> {
    store: &'a SettingsStore,
    scope: Scope,
    trusted: bool,
}

impl<'a> SettingsModel<'a> {
    pub fn new(store: &'a SettingsStore, scope: Scope, workspace_trusted: bool) -> Self {
        Self {
            store,
            scope,
            trusted: workspace_trusted,
        }
    }

    /// "No Settings Found" (nls 21460) | "1 Setting Found" (21462) | "{n} Settings Found" (21457).
    pub fn count_label(n: usize) -> String {
        match n {
            0 => "No Settings Found".into(),
            1 => "1 Setting Found".into(),
            n => format!("{n} Settings Found"),
        }
    }

    fn in_user(&self, key: &str) -> Option<Value> {
        self.store.user_value(key)
    }

    fn in_workspace(&self, key: &str) -> Option<Value> {
        self.store.workspace_file_value(key)
    }

    fn row(&self, spec: &'static SettingSpec, group: &str) -> Row {
        let key = spec.key.as_str();
        let (user, ws) = (self.in_user(key), self.in_workspace(key));
        // What the workspace sets, as VS Code inspects it (`workspaceValue`, WB 8231924
        // `updateScopeOverrides`): never for a key a workspace cannot set, and not a restricted
        // key while untrusted. Only the Workspace tab shows the raw file (it is what is edited).
        let ws_applies = self.workspace_can_set(spec) && !(spec.restricted && !self.trusted);
        let ws_inspected = if ws_applies { ws.clone() } else { None };
        let default = || {
            self.store
                .default_value(key)
                .unwrap_or_else(|| spec.default.clone())
        };
        let (value, modified, elsewhere) = match self.scope {
            Scope::User => (
                user.clone().unwrap_or_else(default),
                user.is_some(),
                ws_inspected.is_some().then_some(Scope::Workspace),
            ),
            Scope::Workspace => (
                ws.clone().or_else(|| user.clone()).unwrap_or_else(default),
                ws.is_some(),
                user.is_some().then_some(Scope::User),
            ),
        };
        let (category, label) = display_title(key);
        Row {
            spec,
            category,
            label,
            value,
            modified,
            modified_elsewhere: elsewhere,
            // WB 8242251 `update`: every restricted setting of the Workspace target while the
            // workspace is untrusted, whatever the file holds; never on the User tab.
            requires_trust: self.scope == Scope::Workspace && spec.restricted && !self.trusted,
            is_default_changed: false,
            group: group.to_string(),
        }
    }

    /// A workspace can hold `spec` (not application or machine scope).
    fn workspace_can_set(&self, spec: &SettingSpec) -> bool {
        !(1..=3).contains(&spec.scope) && !is_application_scoped(&spec.key)
    }

    fn visible(&self, spec: &SettingSpec) -> bool {
        match self.scope {
            Scope::User => true,
            Scope::Workspace => self.workspace_can_set(spec),
        }
    }

    fn passes(&self, filter: &Filter, row: &Row) -> bool {
        let spec = row.spec;
        match filter {
            Filter::Modified => row.modified,
            Filter::Id(ids) => ids
                .split(',')
                .any(|id| id.trim().eq_ignore_ascii_case(&spec.key)),
            Filter::Tag(tag) => spec.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)),
            Filter::Ext(_) => false,
            Filter::Feature(name) => {
                let name = name.to_lowercase();
                let group_end = row.group.rsplit('/').next().unwrap_or("").to_lowercase();
                group_end == name || spec.key.to_lowercase().starts_with(&format!("{name}."))
            }
            Filter::Lang(_) => spec.scope == 6,
            Filter::Untrusted => spec.restricted && !is_application_scoped(&spec.key),
        }
    }

    /// The match class of `text` against a setting: 0 key, 1 label, 2 description, `None`
    /// when some word matches none of them (a documented approximation of
    /// `LocalSearchProvider`'s `SettingMatchType` ranking).
    fn rank(row: &Row, words: &[String]) -> Option<u8> {
        let key = row.spec.key.to_lowercase();
        let key_spaced = format!("{} {}", key.replace('.', " "), row.label.to_lowercase());
        let title = format!(
            "{} {}",
            row.category.to_lowercase(),
            row.label.to_lowercase()
        );
        let desc = row.spec.description.to_lowercase();
        let mut class = 0;
        for w in words {
            let c = if key.contains(w.as_str()) || key_spaced.contains(w.as_str()) {
                0
            } else if title.contains(w.as_str()) {
                1
            } else if desc.contains(w.as_str()) {
                2
            } else {
                return None;
            };
            class = class.max(c);
        }
        Some(class)
    }

    /// The rows `query` lists. With an empty query the Commonly Used block comes first (its
    /// settings appear again in their own group); otherwise a plain list in layout order, or
    /// ranked key, label, description when there is text.
    pub fn rows(&self, query: &Query) -> Vec<Row> {
        let layout = layout();
        let words: Vec<String> = query
            .text
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let mut out = Vec::new();
        if query.is_empty() {
            for key in &layout.common {
                if let Some(spec) = schema::get(key).filter(|s| s.implemented && self.visible(s)) {
                    out.push(self.row(spec, COMMONLY_USED));
                }
            }
        }
        let mut ranked: Vec<(u8, Row)> = Vec::new();
        for spec in &layout.ordered {
            if !self.visible(spec) {
                continue;
            }
            let group = &layout.groups[layout.assignment[spec.key.as_str()]].id;
            let row = self.row(spec, group);
            if !query.filters.iter().all(|f| self.passes(f, &row)) {
                continue;
            }
            if let Some(class) = Self::rank(&row, &words) {
                ranked.push((class, row));
            }
        }
        if !words.is_empty() {
            ranked.sort_by_key(|(class, _)| *class);
        }
        out.extend(ranked.into_iter().map(|(_, r)| r));
        out
    }

    /// The table of contents for `query`: Commonly Used (empty query only), then the layout
    /// groups that hold at least one listed row.
    pub fn toc(&self, query: &Query) -> Vec<TocNode> {
        let layout = layout();
        let rows = self.rows(query);
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for r in &rows {
            *counts.entry(r.group.as_str()).or_default() += 1;
        }
        let mut toc = Vec::new();
        if let Some(&n) = counts.get(COMMONLY_USED) {
            toc.push(TocNode {
                id: COMMONLY_USED.into(),
                label: "Commonly Used".into(),
                count: n,
                children: Vec::new(),
            });
        }
        fn node(i: usize, layout: &Layout, counts: &HashMap<&str, usize>) -> Option<TocNode> {
            let g = &layout.groups[i];
            let children: Vec<TocNode> = (0..layout.groups.len())
                .filter(|&c| layout.groups[c].parent == Some(i))
                .filter_map(|c| node(c, layout, counts))
                .collect();
            let own = counts.get(g.id.as_str()).copied().unwrap_or(0);
            let count = own + children.iter().map(|c| c.count).sum::<usize>();
            (count > 0).then(|| TocNode {
                id: g.id.clone(),
                label: g.label.clone(),
                count,
                children,
            })
        }
        for i in (0..layout.groups.len()).filter(|&i| layout.groups[i].parent.is_none()) {
            if let Some(n) = node(i, layout, &counts) {
                toc.push(n);
            }
        }
        let _ = layout.other;
        toc
    }
}

/// The text of VS Code's "Default Settings" document for the settings notvscode reads: under a
/// `// <category>` heading, each setting's description as `//` comment lines, then
/// `"key": default,`; wrapped in `{ }` (the trailing comma is JSONC).
pub fn default_settings_text() -> String {
    let mut out = String::from("{\n");
    let mut category: Option<&str> = None;
    for spec in schema::implemented() {
        if category != Some(spec.category.as_str()) {
            if category.is_some() {
                out.push('\n');
            }
            let heading = if spec.category.is_empty() {
                "Other"
            } else {
                &spec.category
            };
            out.push_str(&format!("\t// {heading}\n\n"));
            category = Some(&spec.category);
        }
        for line in spec.description.lines() {
            out.push_str(&format!("\t// {line}\n").replace("// \n", "//\n"));
        }
        let value = crate::Layer::defaults_static()
            .get(&spec.key)
            .cloned()
            .unwrap_or_else(|| spec.default.clone());
        let json = serde_json::to_string_pretty(&value)
            .unwrap_or_else(|_| "null".into())
            .replace('\n', "\n\t");
        out.push_str(&format!("\t\"{}\": {json},\n", spec.key));
    }
    out.push_str("}\n");
    out
}
