//! The extensions of this user: a folder each, and a small file with what the user chose.
use crate::{
    ExtensionId, Limits, Manifest, ManifestError, UnpackError, manifest::runs_on, vsix::unpack,
};
use semver::Version;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Unpack(#[from] UnpackError),
    #[error("{0}")]
    Manifest(#[from] ManifestError),
    #[error("the package is {found}, not {wanted}")]
    Another {
        wanted: ExtensionId,
        found: ExtensionId,
    },
    #[error("{id} needs VS Code {engine}; this app runs extensions for {ours}")]
    Engine {
        id: ExtensionId,
        engine: String,
        ours: Version,
    },
    #[error("{0} needs it")]
    Needed(ExtensionId),
}

/// An extension on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub manifest: Manifest,
    pub folder: PathBuf,
    /// The user has it switched on.
    pub enabled: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
struct Choices {
    /// Keys of the extensions that are switched off.
    off: BTreeSet<String>,
    /// Publishers the user said they trust, in lower case.
    publishers: BTreeSet<String>,
}

pub struct Store {
    root: PathBuf,
    /// One change at a time. Reading needs no lock: folders appear and go whole.
    changing: Mutex<()>,
}

const CHOICES: &str = "choices.json";
/// Folders that are being written or removed. Names of extensions never start with a dot.
const HALF: &str = ".half-";

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store {
            root: root.into(),
            changing: Mutex::new(()),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn change(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every installed extension, by name. One that cannot be read is left out, and logged.
    pub fn installed(&self) -> Vec<Installed> {
        let choices = self.choices();
        let mut all: BTreeMap<String, Installed> = BTreeMap::new();
        for folder in self.folders() {
            let manifest = match Manifest::read(&folder) {
                Ok(m) => m,
                Err(e) => {
                    tracing::warn!(folder = %folder.display(), %e, "an extension cannot be read");
                    continue;
                }
            };
            let key = manifest.id.key();
            // An update that was cut short leaves two: the newer counts.
            if all
                .get(&key)
                .is_some_and(|o| o.manifest.version >= manifest.version)
            {
                continue;
            }
            let enabled = !choices.off.contains(&key);
            all.insert(
                key,
                Installed {
                    manifest,
                    folder,
                    enabled,
                },
            );
        }
        let mut all: Vec<Installed> = all.into_values().collect();
        all.sort_by_key(|e| e.manifest.display_name.to_lowercase());
        all
    }

    fn folders(&self) -> Vec<PathBuf> {
        let entries = std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten();
        entries
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .filter(|p| p.join("package.json").is_file())
            .collect()
    }

    /// Unpacks `package` and puts it in the place of any version there is. `wanted` is who the
    /// package must be; `None` takes whoever it is (a file the user chose).
    pub fn install(
        &self,
        package: &Path,
        wanted: Option<&ExtensionId>,
        ours: &Version,
    ) -> Result<Installed, StoreError> {
        let _one = self.change();
        std::fs::create_dir_all(&self.root)?;
        // Beside its final place, so that the move at the end is one step.
        let half = tempfile::Builder::new()
            .prefix(HALF)
            .tempdir_in(&self.root)?;
        let inner = half.path().join("extension");
        std::fs::create_dir(&inner)?;
        unpack(package, &inner, Limits::default())?;
        let manifest = Manifest::read(&inner)?;
        if let Some(wanted) = wanted.filter(|w| **w != manifest.id) {
            return Err(StoreError::Another {
                wanted: wanted.clone(),
                found: manifest.id,
            });
        }
        if !runs_on(&manifest.engine, ours) {
            return Err(StoreError::Engine {
                id: manifest.id,
                engine: manifest.engine,
                ours: ours.clone(),
            });
        }
        let before = self.folders_of(&manifest.id);
        let folder = self
            .root
            .join(format!("{}-{}", manifest.id.key(), manifest.version));
        // The same version again: the old folder makes way first.
        if folder.exists() {
            self.discard(&folder)?;
        }
        std::fs::rename(&inner, &folder)?;
        for old in before.iter().filter(|old| **old != folder) {
            self.discard(old)?;
        }
        let enabled = !self.choices().off.contains(&manifest.id.key());
        Ok(Installed {
            manifest,
            folder,
            enabled,
        })
    }

    fn folders_of(&self, id: &ExtensionId) -> Vec<PathBuf> {
        let is = |f: &PathBuf| Manifest::read(f).is_ok_and(|m| m.id == *id);
        self.folders().into_iter().filter(is).collect()
    }

    /// Out of the list in one step, then deleted.
    fn discard(&self, folder: &Path) -> io::Result<()> {
        let gone = tempfile::Builder::new()
            .prefix(HALF)
            .tempdir_in(&self.root)?;
        std::fs::rename(folder, gone.path().join("gone"))?;
        if let Err(e) = gone.close() {
            tracing::warn!(%e, "an old extension could not be deleted yet");
        }
        Ok(())
    }

    /// Removes `id`. Refused while another installed extension depends on it.
    pub fn uninstall(&self, id: &ExtensionId) -> Result<(), StoreError> {
        let _one = self.change();
        let all = self.installed();
        let needs = |e: &&Installed| e.manifest.id != *id && e.manifest.depends_on.contains(id);
        if let Some(e) = all.iter().find(needs) {
            return Err(StoreError::Needed(e.manifest.id.clone()));
        }
        for folder in self.folders_of(id) {
            self.discard(&folder)?;
        }
        // Installed again one day, it starts switched on.
        self.choose(|c| {
            c.off.remove(&id.key());
        })?;
        Ok(())
    }

    pub fn set_enabled(&self, id: &ExtensionId, on: bool) -> io::Result<()> {
        let _one = self.change();
        self.choose(|c| {
            if on {
                c.off.remove(&id.key());
            } else {
                c.off.insert(id.key());
            }
        })
    }

    pub fn trusts(&self, publisher: &str) -> bool {
        let choices = self.choices();
        choices.publishers.contains(&publisher.to_ascii_lowercase())
    }

    pub fn trust(&self, publisher: &str) -> io::Result<()> {
        let _one = self.change();
        self.choose(|c| {
            c.publishers.insert(publisher.to_ascii_lowercase());
        })
    }

    /// Deletes what an install or removal that was cut short left. Once, at the start.
    pub fn sweep(&self) {
        let _one = self.change();
        for e in std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
        {
            if e.file_name().to_string_lossy().starts_with(HALF) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }

    fn choices(&self) -> Choices {
        let text = std::fs::read(self.root.join(CHOICES)).unwrap_or_default();
        let json: Value = serde_json::from_slice(&text).unwrap_or_default();
        let set = |key: &str| {
            let list = json[key].as_array().into_iter().flatten();
            list.filter_map(|v| Some(v.as_str()?.to_string())).collect()
        };
        Choices {
            off: set("off"),
            publishers: set("trustedPublishers"),
        }
    }

    fn choose(&self, change: impl FnOnce(&mut Choices)) -> io::Result<()> {
        let before = self.choices();
        let mut after = before.clone();
        change(&mut after);
        if after == before {
            return Ok(());
        }
        std::fs::create_dir_all(&self.root)?;
        let json = json!({"off": after.off, "trustedPublishers": after.publishers});
        let mut file = tempfile::Builder::new()
            .prefix(HALF)
            .tempfile_in(&self.root)?;
        io::Write::write_all(&mut file, format!("{json:#}\n").as_bytes())?;
        file.persist(self.root.join(CHOICES))?;
        Ok(())
    }
}
