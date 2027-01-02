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
        let Some(file) = self.file(global, id) else {
            return Ok(());
        };
        let dir = file.parent().unwrap_or(&self.data);
        fs::create_dir_all(dir)?;
        let mut new = tempfile::NamedTempFile::new_in(dir)?;
        io::Write::write_all(&mut new, value.to_string().as_bytes())?;
        new.persist(file)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
