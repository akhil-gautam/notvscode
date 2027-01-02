//! Snippet store, user/workspace snippet folders (R1, R2), and `editor.action.insertSnippet`
//! (`YMi` / `QMi`, 1.143.0 WB 18804458, nls 24219 / 24230–24233).
use crate::{
    globals::AppHandler,
    quick_input::{QuickKind, byte_ranges},
    settings::SettingsWatch,
    suggest_accept::snippet_variables,
    workbench::Workbench,
};
use gpui::{App, Context, Global, Subscription, Window, WindowId};
use nv_command::{Args, CommandId, CommandMeta, Registry};
use nv_editor::snippet_files::{
    FileSnippet, MAX_SNIPPET_FOLDER_ENTRIES, SnippetFileKind, SnippetSet, SnippetSource,
    rewrite_unknown_variables,
};
use nv_palette::QuickPickItem;
use nv_syntax::LanguageRegistry;
use nv_workspace::quick_pick::{compare_anything, matches_fuzzy};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

/// 1.143.0 nls 24231 (1.141.0: 22640).
pub const PICKER_PLACEHOLDER: &str = "Select a snippet";
/// 1.143.0 nls 24230 (1.141.0: 22639).
pub const NO_SNIPPET_AVAILABLE: &str = "No snippet available";
/// 1.143.0 nls 24232 (1.141.0: 22641).
const USER_SNIPPETS_HEADER: &str = "User Snippets";
/// 1.143.0 nls 24233 (1.141.0: 22642).
const WORKSPACE_SNIPPETS_HEADER: &str = "Workspace Snippets";

/// `<home>/Library/Application Support/notvscode/snippets`. `None` without `$HOME`.
pub fn user_snippets_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| user_snippets_dir_in(Path::new(&h)))
}

pub fn user_snippets_dir_in(home: &Path) -> PathBuf {
    home.join("Library")
        .join("Application Support")
        .join("notvscode")
        .join("snippets")
}

/// One workspace folder's `.vscode` snippets, shared by the windows that have that folder
/// open and dropped (releasing its watch) when the last of them leaves or closes.
struct WorkspaceSnippets {
    dir: PathBuf,
    set: SnippetSet,
    watch: Option<SettingsWatch>,
    windows: HashSet<WindowId>,
}

/// Global lazy snippet store (R1): built-ins and user snippets are shared process-wide with
/// one user watch; workspace snippets are kept per workspace folder for its open windows.
pub struct SnippetStore {
    set: SnippetSet,
    user_dir: Option<PathBuf>,
    user_watch: Option<SettingsWatch>,
    workspaces: HashMap<PathBuf, WorkspaceSnippets>,
    window_close_sub: Option<Subscription>,
}

impl Default for SnippetStore {
    fn default() -> Self {
        Self {
            set: SnippetSet::builtin(),
            user_dir: None,
            user_watch: None,
            workspaces: HashMap::new(),
            window_close_sub: None,
        }
    }
}

impl Global for SnippetStore {}

impl SnippetStore {
    /// Number of snippet files parsed so far (R1 laziness test).
    pub fn parse_count(&self) -> usize {
        self.set.parse_count()
            + self
                .workspaces
                .values()
                .map(|w| w.set.parse_count())
                .sum::<usize>()
    }

    /// Number of watched directory slots currently held (1 user watch plus at most one per
    /// open workspace folder).
    pub fn watcher_slots(&self) -> usize {
        self.user_watch.as_ref().map_or(0, |w| w.dirs().len())
            + self
                .workspaces
                .values()
                .filter_map(|w| w.watch.as_ref())
                .map(|w| w.dirs().len())
                .sum::<usize>()
    }
}

/// List direct snippet files in `dir` and register them lazily in `set` (no file reads, R1).
fn register_folder_entries(set: &mut SnippetSet, dir: &Path, is_user: bool) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut count = 0usize;
    for entry in rd.flatten() {
        if count >= MAX_SNIPPET_FOLDER_ENTRIES {
            tracing::warn!(
                dir = %dir.display(),
                limit = MAX_SNIPPET_FOLDER_ENTRIES,
                "snippet folder entry limit reached; skipping remaining files"
            );
            break;
        }
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let kind = if name.ends_with(".code-snippets") {
            if is_user {
                SnippetFileKind::UserGlobal
            } else {
                SnippetFileKind::Workspace
            }
        } else if is_user && let Some(stem) = name.strip_suffix(".json") {
            if stem.is_empty() {
                continue;
            }
            SnippetFileKind::UserLanguage {
                language: stem.to_string(),
            }
        } else {
            continue;
        };
        count += 1;
        let key = format!(
            "{}:{}",
            if is_user { "user" } else { "ws" },
            path.to_string_lossy()
        );
        set.set_lazy_path(&key, kind, path);
    }
}

fn reload_user_snippets(cx: &mut App) {
    let dir = cx.global::<SnippetStore>().user_dir.clone();
    let store = cx.global_mut::<SnippetStore>();
    store.set.clear_source(SnippetSource::User);
    if let Some(dir) = &dir {
        register_folder_entries(&mut store.set, dir, true);
    }
    if let Some(dir) = dir {
        let mut watch = cx.global_mut::<SnippetStore>().user_watch.take();
        if let Some(w) = &mut watch {
            w.follow_dir(cx, &dir, reload_user_snippets);
        }
        cx.global_mut::<SnippetStore>().user_watch = watch;
    }
}

fn reload_workspace_snippets(cx: &mut App) {
    let keys: Vec<PathBuf> = cx
        .global::<SnippetStore>()
        .workspaces
        .keys()
        .cloned()
        .collect();
    for key in keys {
        let Some(dir) = cx
            .global::<SnippetStore>()
            .workspaces
            .get(&key)
            .map(|w| w.dir.clone())
        else {
            continue;
        };
        let mut set = SnippetSet::default();
        register_folder_entries(&mut set, &dir, false);
        let mut watch = cx
            .global_mut::<SnippetStore>()
            .workspaces
            .get_mut(&key)
            .and_then(|w| w.watch.take());
        if let Some(w) = &mut watch {
            w.follow_dir(cx, &dir, reload_workspace_snippets);
        }
        if let Some(entry) = cx.global_mut::<SnippetStore>().workspaces.get_mut(&key) {
            entry.set = set;
            entry.watch = watch;
        }
    }
}

fn detach_snippet_window(store: &mut SnippetStore, window: WindowId) {
    for entry in store.workspaces.values_mut() {
        entry.windows.remove(&window);
    }
    store
        .workspaces
        .retain(|_, entry| !entry.windows.is_empty());
}

fn remove_snippet_window(cx: &mut App, window: WindowId) {
    if cx.has_global::<SnippetStore>() {
        detach_snippet_window(cx.global_mut::<SnippetStore>(), window);
    }
}

/// The snippets of extensions are those in `files`, each with its language and its extension's
/// name; they are read when they are first needed.
pub(crate) fn set_extension_snippets(
    files: &[(PathBuf, Option<&'static str>, &'static str)],
    cx: &mut App,
) {
    let set = &mut cx.default_global::<SnippetStore>().set;
    set.remove_files("extension:");
    for (path, language, name) in files {
        let scopes: &'static [&'static str] = match language {
            Some(language) => Box::leak(Box::new([*language])),
            None => &[],
        };
        let key = format!("extension:{}:{scopes:?}", path.display());
        let kind = SnippetFileKind::Builtin {
            scopes,
            display_name: name,
        };
        set.set_lazy_path(&key, kind, path.clone());
    }
}

/// Register the user snippets folder lazily (R1: no file reads) and watch it non-recursively
/// (R2). Creates the folder if possible (T16-02). `dir: None` keeps built-ins only.
pub fn load_user_snippets(cx: &mut App, dir: Option<PathBuf>) {
    if !cx.has_global::<SnippetStore>() {
        cx.set_global(SnippetStore::default());
    }
    // Drop old watch first so we never hold two user watches.
    cx.global_mut::<SnippetStore>().user_watch = None;
    let watch = dir.as_ref().map(|d| {
        if let Err(err) = std::fs::create_dir_all(d) {
            tracing::info!(dir = %d.display(), %err, "could not create user snippets folder");
        }
        SettingsWatch::new_dir(cx, d, reload_user_snippets)
    });
    let store = cx.global_mut::<SnippetStore>();
    store.user_dir = dir.clone();
    store.user_watch = watch;
    store.set.clear_source(SnippetSource::User);
    if let Some(d) = &dir {
        register_folder_entries(&mut store.set, d, true);
    }
}

/// Set the open workspace folder's `.vscode/*.code-snippets` lazily for one window (`None`:
/// the window leaves its folder's set). A folder shared by several windows has one set and
/// one watch, kept until its last window leaves or closes.
pub fn set_workspace_snippets(cx: &mut App, window: WindowId, folder: Option<&Path>) {
    if !cx.has_global::<SnippetStore>() {
        cx.set_global(SnippetStore::default());
    }
    if cx.global::<SnippetStore>().window_close_sub.is_none() {
        let sub = cx.on_window_closed(remove_snippet_window);
        cx.global_mut::<SnippetStore>().window_close_sub = Some(sub);
    }
    detach_snippet_window(cx.global_mut::<SnippetStore>(), window);
    let Some(folder) = folder else {
        return;
    };
    let key = nv_fs::clean_path(folder);
    let vsc = key.join(".vscode");
    if !cx.global::<SnippetStore>().workspaces.contains_key(&key) {
        let watch = SettingsWatch::new_dir(cx, &vsc, reload_workspace_snippets);
        let mut set = SnippetSet::default();
        register_folder_entries(&mut set, &vsc, false);
        cx.global_mut::<SnippetStore>().workspaces.insert(
            key.clone(),
            WorkspaceSnippets {
                dir: vsc,
                set,
                watch: Some(watch),
                windows: HashSet::new(),
            },
        );
    }
    if let Some(entry) = cx.global_mut::<SnippetStore>().workspaces.get_mut(&key) {
        entry.windows.insert(window);
    }
}

/// `getSnippets(language)` shared via `Arc` (R1 / T16-10), for `folder`'s workspace.
pub fn snippets_for_language(
    cx: &App,
    language: &str,
    folder: Option<&Path>,
    include_no_prefix: bool,
) -> Vec<Arc<FileSnippet>> {
    snippets_for_language_and_path(cx, language, folder, None, include_no_prefix)
}

/// `getSnippets(language, uri)` with `include`/`exclude` filtering (T15-11) for a window on
/// `folder`, shared via `Arc`.
pub fn snippets_for_language_and_path(
    cx: &App,
    language: &str,
    folder: Option<&Path>,
    path: Option<&Path>,
    include_no_prefix: bool,
) -> Vec<Arc<FileSnippet>> {
    if !cx.has_global::<SnippetStore>() {
        return Vec::new();
    }
    let store = cx.global::<SnippetStore>();
    let mut out = store
        .set
        .snippets_for_path(language, path, include_no_prefix);
    if let Some(folder) = folder
        && let Some(ws) = store.workspaces.get(&nv_fs::clean_path(folder))
    {
        out.extend(ws.set.snippets_for_path(language, path, include_no_prefix));
        out.sort_by(|a, b| {
            a.source
                .cmp(&b.source)
                .then_with(|| a.source_label.cmp(&b.source_label))
                .then_with(|| a.name.cmp(&b.name))
        });
    }
    out
}

/// Simulate a folder watch event (re-lists entries lazily without parsing any file, R1).
#[doc(hidden)]
pub fn simulate_snippets_change(cx: &mut App) {
    if !cx.has_global::<SnippetStore>() {
        return;
    }
    reload_user_snippets(cx);
    reload_workspace_snippets(cx);
}

pub struct SnippetPick {
    pub items: Vec<Arc<FileSnippet>>,
    pub rows: Vec<usize>,
    pub query: String,
}

fn snippet_label(s: &FileSnippet) -> &str {
    if s.prefix.is_empty() {
        &s.name
    } else {
        &s.prefix
    }
}

fn snippet_detail(s: &FileSnippet) -> &str {
    if s.description.is_empty() {
        &s.body
    } else {
        &s.description
    }
}

fn header_for(s: &FileSnippet) -> String {
    match s.source {
        SnippetSource::User => USER_SNIPPETS_HEADER.to_string(),
        SnippetSource::Workspace => WORKSPACE_SNIPPETS_HEADER.to_string(),
        SnippetSource::Extension => s.source_label.clone(),
    }
}

fn build_snippet_rows(items: &[Arc<FileSnippet>], query: &str) -> (Vec<QuickPickItem>, Vec<usize>) {
    let q = query.trim();
    let mut rows: Vec<usize> = Vec::new();
    let mut pick_items: Vec<QuickPickItem> = Vec::new();

    if q.is_empty() {
        let mut prev_header: Option<(SnippetSource, String)> = None;
        for (idx, s) in items.iter().enumerate() {
            let hdr = header_for(s);
            let key = (s.source, hdr.clone());
            let separator = if prev_header.as_ref() != Some(&key) {
                prev_header = Some(key);
                Some(hdr)
            } else {
                None
            };
            pick_items.push(QuickPickItem {
                label: snippet_label(s).to_string(),
                description: Some(snippet_detail(s).to_string()),
                separator,
                ..Default::default()
            });
            rows.push(idx);
        }
    } else {
        struct ScoredSnippet {
            idx: usize,
            label_hl: Vec<std::ops::Range<usize>>,
            desc_hl: Vec<std::ops::Range<usize>>,
        }
        let mut scored: Vec<ScoredSnippet> = Vec::new();
        for (idx, s) in items.iter().enumerate() {
            let label = snippet_label(s);
            let detail = snippet_detail(s);
            let lm = matches_fuzzy(q, label);
            let dm = matches_fuzzy(q, detail);
            if lm.is_some() || dm.is_some() {
                scored.push(ScoredSnippet {
                    idx,
                    label_hl: lm.map(|m| byte_ranges(label, &m)).unwrap_or_default(),
                    desc_hl: dm.map(|m| byte_ranges(detail, &m)).unwrap_or_default(),
                });
            }
        }
        scored.sort_by(|a, b| {
            compare_anything(
                snippet_label(&items[a.idx]),
                snippet_label(&items[b.idx]),
                q,
            )
        });
        for ScoredSnippet {
            idx,
            label_hl,
            desc_hl,
        } in scored
        {
            let s = &items[idx];
            pick_items.push(QuickPickItem {
                label: snippet_label(s).to_string(),
                description: Some(snippet_detail(s).to_string()),
                label_highlights: label_hl,
                description_highlights: desc_hl,
                ..Default::default()
            });
            rows.push(idx);
        }
    }
    (pick_items, rows)
}

impl Workbench {
    fn insert_snippet_template(
        &mut self,
        template: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.editor_command_target(window, cx) else {
            return;
        };
        let path = self.doc(doc.id).and_then(|d| d.path.clone());
        let folder = self.folder.clone();
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        let vars = snippet_variables(path, folder, clipboard);
        let view = doc.cursor_view().clone();
        view.update(cx, |v, cx| {
            v.update_editor(cx, |ed| {
                if ed.options.read_only {
                    return;
                }
                let ranges: Vec<std::ops::Range<usize>> =
                    ed.selections().ranges().iter().map(|r| r.range()).collect();
                let _ = ed.insert_snippet(template, &ranges, &vars);
            });
        });
        self.sync_editor_state(window, cx);
    }

    pub(crate) fn insert_snippet_command(
        &mut self,
        args: &Args,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.editor_command_target(window, cx) else {
            return;
        };
        let view = doc.cursor_view().clone();
        let (read_only, active_lang) = {
            let e = view.read(cx).editor();
            (e.options.read_only, e.language().id.to_string())
        };
        if read_only {
            return;
        }
        let doc_path = self.doc(doc.id).and_then(|d| d.path.clone());
        let obj = args.0.as_object();
        let snippet_arg = obj
            .and_then(|m| m.get("snippet"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let lang_arg = obj
            .and_then(|m| m.get("langId"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let name_arg = obj
            .and_then(|m| m.get("name"))
            .and_then(|v| v.as_str())
            .map(str::to_string);

        if let Some(raw) = snippet_arg {
            // T15-15: `snippet` argument is wrapped as a file snippet, so unknown variables become placeholders.
            let code = rewrite_unknown_variables(&raw);
            self.insert_snippet_template(&code, window, cx);
            return;
        }

        let lang_id = match lang_arg {
            Some(id) => {
                if id != "plaintext" && LanguageRegistry::builtin().by_id(&id).is_none() {
                    return;
                }
                id
            }
            None => active_lang,
        };

        if let Some(name) = name_arg {
            // T15-11: Insert Snippet by `name` does not pass uri.
            let snips = snippets_for_language(cx, &lang_id, self.folder.as_deref(), true);
            if let Some(found) = snips.into_iter().find(|s| s.name == name) {
                self.insert_snippet_template(&found.code_snippet, window, cx);
            }
            return;
        }

        // Open picker (`QMi`).
        let items = snippets_for_language_and_path(
            cx,
            &lang_id,
            self.folder.as_deref(),
            doc_path.as_deref(),
            true,
        );
        let kind = QuickKind::Snippet(SnippetPick {
            items,
            rows: Vec::new(),
            query: String::new(),
        });
        self.show_quick(PICKER_PLACEHOLDER, kind, window, cx);
    }

    pub fn refresh_snippet_pick(&mut self, query: &str, cx: &mut Context<Self>) {
        let Some(q) = self.quick.as_mut() else {
            return;
        };
        let QuickKind::Snippet(pick) = &mut q.kind else {
            return;
        };
        pick.query = query.to_string();
        let (pick_items, rows) = build_snippet_rows(&pick.items, query);
        let empty = pick_items.is_empty();
        pick.rows = rows;
        let picker = q.picker.clone();
        picker.update(cx, |p, cx| {
            if empty {
                p.set_items(Vec::new(), None, cx);
                p.set_message(Some(NO_SNIPPET_AVAILABLE.to_string()), cx);
            } else {
                p.set_message(None, cx);
                p.set_items(pick_items, Some(0), cx);
            }
        });
    }

    pub fn accept_snippet_row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let snippet = self.quick.as_ref().and_then(|q| {
            let QuickKind::Snippet(pick) = &q.kind else {
                return None;
            };
            let &idx = pick.rows.get(row)?;
            pick.items.get(idx).cloned()
        });
        self.close_quick(window, cx);
        if let Some(s) = snippet {
            self.insert_snippet_template(&s.code_snippet, window, cx);
        }
    }
}

pub(crate) fn register_snippet_commands(reg: &mut Registry<AppHandler>) {
    reg.register(
        CommandMeta {
            id: CommandId("editor.action.insertSnippet"),
            title: "Insert Snippet",
            category: None,
        },
        Rc::new(|args: &Args, _window, cx| {
            let args = args.clone();
            Workbench::update_active(cx, move |wb, window, cx| {
                wb.insert_snippet_command(&args, window, cx)
            })
        }),
    )
    .expect("unique");
}
