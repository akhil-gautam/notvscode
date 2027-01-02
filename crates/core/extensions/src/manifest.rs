//! `package.json` of an extension, with its texts filled in from `package.nls.json`.
use crate::ExtensionId;
use semver::{Version, VersionReq};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("package.json could not be read: {0}")]
    Io(#[from] std::io::Error),
    #[error("package.json is not valid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("package.json has no valid {0}")]
    Missing(&'static str),
}

/// What an extension may do in a folder the user does not trust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untrusted {
    Runs,
    /// It runs, and restricts itself.
    Limited,
    Off,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub id: ExtensionId,
    pub version: Version,
    pub display_name: String,
    pub description: String,
    /// The VS Code versions it is for, such as `^1.90.0`.
    pub engine: String,
    /// It has code of its own, for the extension host.
    pub has_code: bool,
    pub untrusted: Untrusted,
    pub depends_on: Vec<ExtensionId>,
    pub pack: Vec<ExtensionId>,
    /// Inside the extension's folder.
    pub icon: Option<PathBuf>,
    /// The whole file, texts filled in: what the extension host is given.
    pub json: Value,
}

/// `path` of a manifest, when it stays inside the extension's folder.
pub fn inside(path: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in Path::new(path).components() {
        match part {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Whether an extension for `engine` runs on VS Code `version`.
pub fn runs_on(engine: &str, version: &Version) -> bool {
    let engine = engine.trim();
    // `1.90.x` and `*` mean the same here as to npm; what nobody can read is no promise.
    engine == "*" || VersionReq::parse(engine).is_ok_and(|r| r.matches(version))
}

impl Manifest {
    pub fn read(folder: &Path) -> Result<Manifest, ManifestError> {
        let json = std::fs::read(folder.join("package.json"))?;
        // Without the texts the keys show, which is no reason to refuse the extension.
        let texts = std::fs::read(folder.join("package.nls.json")).unwrap_or_default();
        Manifest::parse(&json, &texts)
    }

    pub fn parse(json: &[u8], texts: &[u8]) -> Result<Manifest, ManifestError> {
        let mut json: Value = serde_json::from_slice(without_bom(json))?;
        if let Ok(texts) = serde_json::from_slice(without_bom(texts)) {
            fill(&mut json, &texts);
        }
        let text = |key: &str| json[key].as_str().unwrap_or_default().trim().to_string();
        let id = ExtensionId::new(&text("publisher"), &text("name"))
            .ok_or(ManifestError::Missing("name and publisher"))?;
        let version =
            Version::parse(&text("version")).map_err(|_| ManifestError::Missing("version"))?;
        let engine = json["engines"]["vscode"]
            .as_str()
            .ok_or(ManifestError::Missing("engines.vscode"))?
            .to_string();
        let ids = |key: &str| -> Vec<ExtensionId> {
            let list = json[key].as_array().into_iter().flatten();
            list.filter_map(|v| ExtensionId::parse(v.as_str()?))
                .collect()
        };
        let has_code = json["main"].is_string();
        // Without a word about it, code stays off and the rest is harmless (`extensionManifestPropertiesService`).
        let untrusted = match &json["capabilities"]["untrustedWorkspaces"]["supported"] {
            Value::Bool(true) => Untrusted::Runs,
            Value::String(s) if s == "limited" => Untrusted::Limited,
            _ if !has_code => Untrusted::Runs,
            _ => Untrusted::Off,
        };
        let display_name = Some(text("displayName")).filter(|s| !s.is_empty());
        Ok(Manifest {
            display_name: display_name.unwrap_or_else(|| id.name().to_string()),
            description: text("description"),
            icon: json["icon"].as_str().and_then(inside),
            depends_on: ids("extensionDependencies"),
            pack: ids("extensionPack"),
            id,
            version,
            engine,
            has_code,
            untrusted,
            json,
        })
    }
}

fn without_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
}

/// Replaces every text that is `%key%` with the text of that key.
fn fill(value: &mut Value, texts: &Value) {
    match value {
        Value::String(s) => {
            let key = s.strip_prefix('%').and_then(|s| s.strip_suffix('%'));
            let Some(found) = key.and_then(|k| texts.get(k)) else {
                return;
            };
            // A text is given alone, or with a comment for the translators.
            if let Some(t) = found.as_str().or_else(|| found["message"].as_str()) {
                *s = t.to_string();
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|v| fill(v, texts)),
        Value::Object(map) => map.values_mut().for_each(|v| fill(v, texts)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(json: Value, texts: Value) -> Result<Manifest, ManifestError> {
        Manifest::parse(json.to_string().as_bytes(), texts.to_string().as_bytes())
    }

    #[test]
    fn texts_are_filled_in_wherever_they_are() {
        let m = read(
            json!({
                "publisher": "a", "name": "b", "version": "1.2.3", "engines": {"vscode": "*"},
                "displayName": "%name%", "description": "100%", "main": "./x",
                "contributes": {"commands": [{"title": "%go%"}, {"title": "%gone%"}]},
                "extensionDependencies": ["c.d", "not one"],
            }),
            json!({"name": "Bee", "go": {"message": "Go", "comment": ["a button"]}}),
        )
        .unwrap();
        assert_eq!((&*m.display_name, &*m.description), ("Bee", "100%"));
        let commands = &m.json["contributes"]["commands"];
        assert_eq!(commands[0]["title"], "Go");
        assert_eq!(commands[1]["title"], "%gone%");
        assert_eq!(m.depends_on, [ExtensionId::parse("c.d").unwrap()]);
        assert!(m.has_code);
        assert_eq!(m.untrusted, Untrusted::Off, "code that says nothing");
    }

    #[test]
    fn a_manifest_without_an_identity_is_refused() {
        let whole = json!({"publisher": "a", "name": "b", "version": "1.0.0", "engines": {"vscode": "^1.0.0"}});
        assert!(read(whole.clone(), json!(null)).is_ok());
        for key in ["publisher", "name", "version", "engines"] {
            let mut part = whole.clone();
            part.as_object_mut().unwrap().remove(key);
            assert!(read(part, json!(null)).is_err(), "without {key}");
        }
        let mut odd = whole;
        odd["name"] = json!("../b");
        assert!(read(odd, json!(null)).is_err());
    }

    #[test]
    fn a_path_of_a_manifest_stays_in_its_folder() {
        assert_eq!(inside("./img/a.png"), Some("img/a.png".into()));
        for bad in ["../a", "img/../../a", "/etc/passwd", "", "."] {
            assert_eq!(inside(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_engine_says_which_versions_it_runs_on() {
        let v = Version::new(1, 143, 0);
        for yes in [
            "*", "^1.0.0", "^1.143.0", ">=1.90.0", "1.x", "1.143.x", "~1.143.0",
        ] {
            assert!(runs_on(yes, &v), "{yes}");
        }
        for no in ["^1.144.0", "^1.143.1", "^2.0.0", "", "newest"] {
            assert!(!runs_on(no, &v), "{no}");
        }
    }
}
