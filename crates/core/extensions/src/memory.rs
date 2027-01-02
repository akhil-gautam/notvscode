//! What extensions keep between runs (`globalState` and `workspaceState`): one file for each, in
//! the folder VS Code would give the extension for its own files too.
use crate::ExtensionId;
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// The state of the extensions of one window.
#[derive(Clone, Debug)]
pub struct Memory {
    data: PathBuf,
    /// The folder's id; without a folder nothing is kept for it.
    workspace: Option<String>,
}

impl Memory {
    pub fn new(data: &Path, workspace: Option<&str>) -> Memory {
        Memory {
            data: data.to_path_buf(),
            workspace: workspace.map(str::to_string),
        }
    }

    fn file(&self, global: bool, id: &str) -> Option<PathBuf> {
        // The id comes from the extension host; it is no path.
        let id = ExtensionId::parse(id)?;
        let dir = if global {
            self.data.join("globalState")
        } else {
            self.data
                .join("workspaceState")
                .join(self.workspace.as_ref()?)
        };
        Some(dir.join(format!("{}.json", id.key())))
    }

    /// The state of extension `id` as it was last kept, as JSON.
    pub fn get(&self, global: bool, id: &str) -> Option<String> {
        let text = fs::read_to_string(self.file(global, id)?).ok()?;
        // Half a file is no state.
        serde_json::from_str::<Value>(&text).ok()?;
        Some(text)
    }

    /// Keeps `value` as the whole state of extension `id`.
    pub fn set(&self, global: bool, id: &str, value: &Value) -> io::Result<()> {
        match self.file(global, id) {
            Some(file) => self.write(file, value),
            None => Ok(()),
        }
    }

    fn write(&self, file: PathBuf, value: &Value) -> io::Result<()> {
        let dir = file.parent().unwrap_or(&self.data);
        fs::create_dir_all(dir)?;
        let mut new = tempfile::NamedTempFile::new_in(dir)?;
        io::Write::write_all(&mut new, value.to_string().as_bytes())?;
        new.persist(file)?;
        Ok(())
    }

    fn names(&self, id: &ExtensionId) -> PathBuf {
        let dir = self.data.join("secretNames");
        dir.join(format!("{}.json", id.key()))
    }

    /// The names of the secrets extension `id` keeps; the secrets are not on disk.
    pub fn secrets(&self, id: &ExtensionId) -> Vec<String> {
        let text = fs::read_to_string(self.names(id)).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    /// Notes that extension `id` has a secret `name`, or has it no more.
    pub fn keep_secret(&self, id: &ExtensionId, name: &str, there: bool) -> io::Result<()> {
        let mut all = self.secrets(id);
        if all.iter().any(|n| n == name) == there {
            return Ok(());
        }
        if there {
            all.push(name.to_string());
        } else {
            all.retain(|n| n != name);
        }
        self.write(self.names(id), &all.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id(text: &str) -> ExtensionId {
        ExtensionId::parse(text).unwrap()
    }

    #[test]
    fn only_the_names_of_secrets_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let m = Memory::new(dir.path(), None);
        let (one, other) = (id("a.b"), id("a.c"));
        m.keep_secret(&one, "x", true).unwrap();
        m.keep_secret(&one, "y", true).unwrap();
        m.keep_secret(&one, "x", true).unwrap();
        assert_eq!(m.secrets(&one), ["x", "y"]);
        m.keep_secret(&one, "x", false).unwrap();
        assert_eq!(
            (m.secrets(&one), m.secrets(&other)),
            (vec!["y".into()], vec![])
        );
    }

    #[test]
    fn state_is_kept_for_all_folders_and_for_one() {
        let dir = tempfile::tempdir().unwrap();
        let one = Memory::new(dir.path(), Some("one"));
        assert_eq!(one.get(true, "a.b"), None);
        one.set(true, "A.b", &json!({"x": 1})).unwrap();
        one.set(false, "a.b", &json!({"x": 2})).unwrap();
        let two = Memory::new(dir.path(), Some("two"));
        assert_eq!(two.get(true, "a.B").as_deref(), Some(r#"{"x":1}"#));
        assert_eq!(two.get(false, "a.b"), None);
        assert_eq!(one.get(false, "a.b").as_deref(), Some(r#"{"x":2}"#));
        let none = Memory::new(dir.path(), None);
        none.set(false, "a.b", &json!({})).unwrap();
        assert_eq!(none.get(false, "a.b"), None);

        one.set(true, "../../x.y", &json!({})).unwrap();
        assert_eq!(one.get(true, "../../x.y"), None);
        let names = |p: &Path| fs::read_dir(p).unwrap().count();
        assert_eq!(names(dir.path()), 2, "nothing outside its folders");
        fs::write(dir.path().join("globalState/a.b.json"), "{\"x\":").unwrap();
        assert_eq!(one.get(true, "a.b"), None);
    }
}
