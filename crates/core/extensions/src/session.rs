//! What the extension host is told of a window, and when a window needs one at all.
use crate::{ExtensionId, Installed, Runtime, Untrusted, VSCODE};
use nv_exthost::{Launch, dto::file_uri};
use serde_json::{Map, Value, json};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

/// The extensions of `all` that may run code in a window.
pub fn runnable(all: &[Installed], trusted: bool) -> Vec<&Installed> {
    let may = |e: &&Installed| {
        let m = &e.manifest;
        e.enabled && m.has_code && (trusted || m.untrusted != Untrusted::Off)
    };
    let mut may: Vec<&Installed> = all.iter().filter(may).collect();
    // One whose needs are not met would fail to start: it is left out, and then whoever needs it.
    loop {
        let met = |e: &Installed| {
            let needs = e.manifest.depends_on.iter().filter(|d| !d.is_builtin());
            let there = |d: &ExtensionId| all.iter().any(|o| o.enabled && o.manifest.id == *d);
            let runs = |d: &ExtensionId| may.iter().any(|o| o.manifest.id == *d);
            let has_code = |d: &ExtensionId| {
                all.iter()
                    .any(|o| o.manifest.id == *d && o.manifest.has_code)
            };
            needs
                .into_iter()
                .all(|d| there(d) && (runs(d) || !has_code(d)))
        };
        let keep: Vec<&Installed> = may.iter().copied().filter(|e| met(e)).collect();
        if keep.len() == may.len() {
            return may;
        }
        may = keep;
    }
}

/// The events an extension starts at: those it names, and those that follow from what it
/// contributes (the `activationEventsGenerator`s of VS Code's extension points).
pub fn activation_events(manifest: &Value) -> Vec<String> {
    let strings = manifest["activationEvents"]
        .as_array()
        .into_iter()
        .flatten();
    let mut events: Vec<String> = strings
        .filter_map(|v| Some(v.as_str()?.to_string()))
        .collect();
    let contributes = &manifest["contributes"];
    let mut from = |point: &str, event: &str, key: &str, also: Option<&str>| {
        // A point takes a list, and some also a single one.
        let of = match &contributes[point] {
            Value::Array(list) => list.iter().collect(),
            one @ Value::Object(_) => vec![one],
            _ => Vec::new(),
        };
        for c in of {
            let id = c[key].as_str().filter(|s| !s.is_empty());
            if let Some(id) = id.filter(|_| also.is_none_or(|a| !c[a].is_null())) {
                events.push(format!("{event}:{id}"));
            }
        }
    };
    from("commands", "onCommand", "command", None);
    // A language that only names files starts nobody.
    from("languages", "onLanguage", "id", Some("configuration"));
    from("taskDefinitions", "onTaskType", "type", None);
    from("authentication", "onAuthenticationRequest", "id", None);
    from("customEditors", "onCustomEditor", "viewType", None);
    from("walkthroughs", "onWalkthrough", "id", None);
    from("languageModelTools", "onLanguageModelTool", "name", None);
    let views = contributes["views"].as_object().into_iter().flatten();
    for view in views.flat_map(|(_, list)| list.as_array().into_iter().flatten()) {
        if let Some(id) = view["id"].as_str().filter(|s| !s.is_empty()) {
            events.push(format!("onView:{id}"));
        }
    }
    events.sort();
    events.dedup();
    events
}

/// Whether any of `extensions` waits for `event`.
pub fn waits_for(extensions: &[&Installed], event: &str) -> bool {
    let waits = |e: &&Installed| {
        activation_events(&e.manifest.json)
            .iter()
            .any(|a| a == event)
    };
    extensions.iter().any(waits)
}

/// Whether any of `extensions` starts with the window, whatever is done in it.
pub fn starts_at_once(extensions: &[&Installed], folder: Option<&Path>) -> bool {
    let at_once = |event: String| {
        event == "*"
            || event == "onStartupFinished"
            || event
                .strip_prefix("workspaceContains:")
                .zip(folder)
                .is_some_and(|(what, folder)| contains(folder, &[what]))
    };
    let events = |e: &&Installed| activation_events(&e.manifest.json);
    extensions.iter().flat_map(events).any(at_once)
}

/// How many entries of a folder are looked at for a pattern.
const LOOK_AT: usize = 100_000;

/// Whether `folder` has a file that one of `patterns` names: a path in it, or a glob.
pub fn contains(folder: &Path, patterns: &[&str]) -> bool {
    let is_glob = |p: &&&str| p.contains(['*', '?', '{', '[']);
    let (globs, paths): (Vec<&str>, Vec<&str>) = patterns.iter().partition(is_glob);
    let inside = |p: &str| crate::manifest::inside(p.trim_start_matches('/'));
    let there = |p: &&str| inside(p).is_some_and(|p| folder.join(p).exists());
    paths.iter().any(there) || !globs.is_empty() && !find_files(folder, &globs, &[], 1).is_empty()
}

/// The files of `folder` that one of `include` fits and none of `exclude`, at most `most`. The
/// nearest come first: what marks a project lies at its top. Git's own folder and installed
/// packages are not looked into.
pub fn find_files(
    folder: &Path,
    include: &[&str],
    exclude: &[String],
    most: usize,
) -> Vec<PathBuf> {
    let (include, exclude) = (Globs::new(include), Globs::new(exclude));
    let mut found = Vec::new();
    let mut waiting = std::collections::VecDeque::from([folder.to_path_buf()]);
    let mut left = LOOK_AT;
    while let Some(dir) = waiting.pop_front() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if left == 0 || found.len() >= most {
                return found;
            }
            left -= 1;
            let path = entry.path();
            let inner = path.strip_prefix(folder).unwrap_or(&path);
            if exclude.fit(inner) {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {
                    let name = entry.file_name();
                    if name != "node_modules" && name != ".git" {
                        waiting.push_back(path);
                    }
                }
                Ok(_) if include.fit(inner) => found.push(path),
                _ => {}
            }
        }
    }
    found
}

/// Several of VS Code's globs as one; those that are none are left out.
struct Globs(globset::GlobSet);

impl Globs {
    fn new<S: AsRef<str>>(all: &[S]) -> Globs {
        let mut set = globset::GlobSetBuilder::new();
        for glob in all {
            let glob = globset::GlobBuilder::new(glob.as_ref());
            if let Ok(glob) = { glob }.literal_separator(true).build() {
                set.add(glob);
            }
        }
        Globs(set.build().unwrap_or_else(|_| globset::GlobSet::empty()))
    }

    fn fit(&self, path: &Path) -> bool {
        self.0.is_match(path)
    }
}

/// A setting's default: without one of its own, the empty value of its type
/// (`getDefaultValue`).
fn default_of(schema: &Value) -> Value {
    if let Some(v) = schema.get("default") {
        return v.clone();
    }
    let kind = &schema["type"];
    match kind.as_str().or_else(|| kind[0].as_str()) {
        Some("boolean") => json!(false),
        Some("integer" | "number") => json!(0),
        Some("string") => json!(""),
        Some("array") => json!([]),
        Some("object") => json!({}),
        _ => Value::Null,
    }
}

/// The settings `extensions` contribute, with their defaults, by dotted name.
pub fn default_settings<'a>(
    extensions: impl IntoIterator<Item = &'a Installed>,
) -> Map<String, Value> {
    let mut all = Map::new();
    for e in extensions {
        let c = &e.manifest.json["contributes"]["configuration"];
        let parts = match c {
            Value::Array(list) => list.iter().collect(),
            one => vec![one],
        };
        for (key, schema) in parts
            .iter()
            .filter_map(|p| p["properties"].as_object())
            .flatten()
        {
            all.entry(key.clone()).or_insert_with(|| default_of(schema));
        }
    }
    all
}

/// `IConfigurationModel` of settings by dotted name; a `[language]` key is an override.
pub fn settings_model(settings: &Map<String, Value>) -> Value {
    let (mut contents, mut keys, mut overrides) = (json!({}), Vec::new(), Vec::new());
    for (key, value) in settings {
        if key.starts_with('[') {
            let languages = key.split(['[', ']']).filter(|s| !s.is_empty());
            let languages: Vec<&str> = languages.collect();
            let inner = value.as_object().cloned().unwrap_or_default();
            let model = settings_model(&inner);
            overrides.push(json!({
                "identifiers": languages, "contents": model["contents"], "keys": model["keys"],
            }));
            continue;
        }
        keys.push(key.clone());
        let mut at = &mut contents;
        for part in key.split('.') {
            // `a` and `a.b` cannot both be: the longer one counts, as in `addToValueTree`.
            if !at.is_object() {
                *at = json!({});
            }
            at = &mut at[part];
        }
        // `a.b` came first: `a` joins what is there.
        match (at.as_object_mut(), value) {
            (Some(there), Value::Object(more)) => {
                for (k, v) in more {
                    there.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            (Some(_), _) => {}
            (None, value) => *at = value.clone(),
        }
    }
    json!({"contents": contents, "keys": keys, "overrides": overrides})
}

/// `IConfigurationInitData` from the layers, the lowest first.
pub fn configuration(
    defaults: &Map<String, Value>,
    user: &Map<String, Value>,
    workspace: &Map<String, Value>,
) -> Value {
    let none = || json!({"contents": {}, "keys": [], "overrides": []});
    json!({
        "defaults": settings_model(defaults), "policy": none(), "application": none(),
        "userLocal": settings_model(user), "userRemote": none(),
        "workspace": settings_model(workspace), "folders": [], "configurationScopes": [],
    })
}

/// `IWorkspaceData` of a window with one folder, or without any.
pub fn workspace(folder: Option<&Path>, id: &str) -> Value {
    let Some(folder) = folder else {
        return Value::Null;
    };
    let name = folder.file_name().unwrap_or(folder.as_os_str());
    let name = name.to_string_lossy();
    json!({
        "id": id, "name": name, "isUntitled": false,
        "folders": [{"uri": file_uri(folder), "name": name, "index": 0}],
    })
}

/// Where the host of a window runs and keeps things.
pub struct Place<'a> {
    pub runtime: &'a Runtime,
    pub folder: Option<&'a Path>,
    /// Tells this folder's data from another's; safe as a file name.
    pub id: &'a str,
    /// The app's folder for what extensions keep.
    pub data: &'a Path,
    pub logs: &'a Path,
    pub home: PathBuf,
    /// The user's environment, as their login shell has it.
    pub env: Vec<(OsString, OsString)>,
}

/// Everything to start the host of a window with `extensions`.
pub fn launch(place: Place<'_>, extensions: &[&Installed]) -> Launch {
    let (mut list, mut ids, mut events) = (Vec::new(), Vec::new(), Map::new());
    let mut add = |mut json: Value, id: String, folder: &Path, builtin: bool| {
        let key = id.to_lowercase();
        let identifier = json!({"value": id, "_lower": key});
        events.insert(key, json!(activation_events(&json)));
        json["id"] = json!(id);
        json["identifier"] = identifier.clone();
        json["extensionLocation"] = file_uri(folder);
        json["isBuiltin"] = json!(builtin);
        json["isUserBuiltin"] = json!(false);
        json["isUnderDevelopment"] = json!(false);
        json["targetPlatform"] = json!("undefined");
        list.push(json);
        ids.push(identifier);
    };
    // Parts of VS Code that are needed by name only: empty ones stand in for them, or whoever
    // depends on them would not start.
    let mut builtin: Vec<String> = Vec::new();
    for e in extensions {
        let m = &e.manifest;
        add(m.json.clone(), m.id.to_string(), &e.folder, false);
        for d in m.depends_on.iter().filter(|d| d.is_builtin()) {
            if !builtin.contains(&d.key()) {
                builtin.push(d.key());
            }
        }
    }
    for id in builtin {
        let (publisher, name) = id.split_once('.').unwrap_or(("vscode", &id));
        let json = json!({
            "publisher": publisher, "name": name, "version": VSCODE, "engines": {"vscode": "*"},
        });
        add(json, id.clone(), &place.runtime.root, true);
    }
    let name = place
        .folder
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy());
    let workspace = place.folder.map(|_| json!({"id": place.id, "name": name}));
    let init = json!({
        "version": VSCODE, "quality": "stable", "parentPid": std::process::id(),
        "environment": {
            "isExtensionDevelopmentDebug": false, "isExtensionTelemetryLoggingOnly": false,
            "appName": "notvscode", "appHost": "desktop", "appLanguage": "en",
            "appUriScheme": "notvscode", "appRoot": file_uri(&place.runtime.root),
            "globalStorageHome": file_uri(&place.data.join("globalStorage")),
            "workspaceStorageHome": file_uri(&place.data.join("workspaceStorage")),
        },
        "workspace": workspace,
        "remote": {"isRemote": false, "connectionData": null},
        "consoleForward": {"includeStack": false, "logNative": false},
        "extensions": {
            "versionId": 1, "allExtensions": list, "myExtensions": ids, "activationEvents": events,
        },
        // Nothing that tells this computer or its user apart.
        "telemetryInfo": {
            "sessionId": "", "machineId": "", "sqmId": "", "devDeviceId": "", "firstSessionDate": "",
        },
        "logLevel": 3, "loggers": [], "logsLocation": file_uri(place.logs),
        "autoStart": true, "uiKind": 1,
    });
    Launch {
        node: place.runtime.node.clone(),
        root: place.runtime.root.clone(),
        cwd: place.home,
        env: place.env,
        init,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Manifest;

    fn ext(id: &str, more: Value) -> Installed {
        let (publisher, name) = id.split_once('.').unwrap();
        let mut m = json!({"publisher": publisher, "name": name, "version": "1.0.0",
            "engines": {"vscode": "*"}, "main": "x"});
        for (k, v) in more.as_object().unwrap() {
            m[k] = v.clone();
        }
        Installed {
            manifest: Manifest::parse(m.to_string().as_bytes(), b"").unwrap(),
            folder: "/x".into(),
            enabled: true,
        }
    }

    fn names(of: &[&Installed]) -> Vec<String> {
        of.iter().map(|e| e.manifest.id.to_string()).collect()
    }

    #[test]
    fn who_may_run_depends_on_trust_and_on_what_it_needs() {
        let free = json!({"capabilities": {"untrustedWorkspaces": {"supported": true}}});
        let mut off = ext("a.off", json!({}));
        off.enabled = false;
        let all = [
            ext("a.code", json!({})),
            ext("a.free", free),
            ext("a.theme", json!({"main": null})),
            off,
            ext("a.needs", json!({"extensionDependencies": ["a.off"]})),
            ext("a.needs2", json!({"extensionDependencies": ["a.needs"]})),
            ext(
                "a.fine",
                json!({"extensionDependencies": ["A.theme", "a.code", "vscode.yaml"]}),
            ),
            ext("a.gone", json!({"extensionDependencies": ["b.gone"]})),
        ];
        assert_eq!(names(&runnable(&all, true)), ["a.code", "a.free", "a.fine"]);
        assert_eq!(names(&runnable(&all, false)), ["a.free"]);
    }

    #[test]
    fn what_is_contributed_starts_an_extension_too() {
        let m = json!({
            "activationEvents": ["onLanguage:js", "onCommand:a"],
            "contributes": {
                "commands": [{"command": "a"}, {"command": "b"}, {}],
                "languages": [{"id": "x", "configuration": "./x"}, {"id": "y"}],
                "views": {"explorer": [{"id": "v"}]},
                "customEditors": {"viewType": "c"},
            },
        });
        let want = [
            "onCommand:a",
            "onCommand:b",
            "onCustomEditor:c",
            "onLanguage:js",
            "onLanguage:x",
            "onView:v",
        ];
        assert_eq!(activation_events(&m), want);
        let e = ext("a.b", m);
        assert!(waits_for(&[&e], "onCommand:b") && !waits_for(&[&e], "onLanguage:y"));
    }

    #[test]
    fn a_folder_starts_who_looks_for_what_is_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("sub/node_modules/p")).unwrap();
        std::fs::write(root.join("sub/a.toml"), "").unwrap();
        std::fs::write(root.join("sub/node_modules/p/b.lock"), "").unwrap();
        let at_once = |event: &str| {
            let e = ext("a.b", json!({"activationEvents": [event]}));
            starts_at_once(&[&e], Some(root))
        };
        for yes in [
            "*",
            "onStartupFinished",
            "workspaceContains:sub/a.toml",
            "workspaceContains:**/*.toml",
            "workspaceContains:/sub",
        ] {
            assert!(at_once(yes), "{yes}");
        }
        for no in [
            "onLanguage:js",
            "workspaceContains:a.toml",
            "workspaceContains:*.toml",
            "workspaceContains:**/*.lock",
            "workspaceContains:../..",
        ] {
            assert!(!at_once(no), "{no}");
        }
        let e = ext(
            "a.b",
            json!({"activationEvents": ["workspaceContains:sub"]}),
        );
        assert!(!starts_at_once(&[&e], None), "no folder, nothing in it");
    }

    #[test]
    fn settings_become_the_tree_extensions_read() {
        let e = ext(
            "a.b",
            json!({"contributes": {"configuration": [
                {"properties": {"p.width": {"default": 80}, "p.on": {"type": "boolean"},
                    "p.list": {"type": ["array", "null"]}}},
                {"properties": {"p.any": {}}},
            ]}}),
        );
        let m = settings_model(&default_settings([&e]));
        let want = json!({"p": {"width": 80, "on": false, "list": [], "any": null}});
        assert_eq!(m["contents"], want);
        assert_eq!(m["keys"].as_array().unwrap().len(), 4);

        let user = json!({"a.b": 1, "a": {"b": 2, "c": 3}, "x": 5, "x.y": 6,
            "[js][ts]": {"p.width": 100}});
        let m = settings_model(user.as_object().unwrap());
        assert_eq!(m["contents"]["a"]["c"], 3);
        assert_eq!(m["contents"]["x"], json!({"y": 6}));
        let o = &m["overrides"][0];
        assert_eq!(o["identifiers"], json!(["js", "ts"]));
        assert_eq!(o["contents"], json!({"p": {"width": 100}}));
    }

    #[test]
    fn the_start_data_names_everybody_and_no_user() {
        let e = ext("Ab.Cd", json!({"extensionDependencies": ["vscode.docker"]}));
        let runtime = Runtime {
            node: "/r/node".into(),
            root: "/r".into(),
        };
        let l = launch(
            Place {
                runtime: &runtime,
                folder: Some(Path::new("/w/proj")),
                id: "f00",
                data: Path::new("/d"),
                logs: Path::new("/l"),
                home: "/h".into(),
                env: Vec::new(),
            },
            &[&e],
        );
        let all = l.init["extensions"]["allExtensions"].as_array().unwrap();
        let ids: Vec<&str> = all.iter().map(|e| e["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["Ab.Cd", "vscode.docker"]);
        assert!(l.init["extensions"]["activationEvents"]["ab.cd"].is_array());
        assert_eq!(l.init["workspace"], json!({"id": "f00", "name": "proj"}));
        let told = l.init["telemetryInfo"].as_object().unwrap();
        assert!(told.values().all(|v| v == ""), "{told:?}");
    }
}
