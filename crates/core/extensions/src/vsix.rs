//! Unpacking a `.vsix`, a zip file whose `extension/` folder is the extension.
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read, Write},
    path::Path,
};
use zip::ZipArchive;

/// More than any extension needs. A package beyond them is broken or meant to fill the disk.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub files: usize,
    pub bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            files: 100_000,
            bytes: 2 << 30,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UnpackError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("the package is damaged: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("the package holds the unsafe file name {0:?}")]
    Name(String),
    #[error("the package is too large")]
    TooLarge,
    #[error("the package holds no extension")]
    Empty,
}

/// Writes the files below `extension/` of `package` into `to`, an empty folder. On an error `to`
/// holds a part, which the caller removes.
pub fn unpack(package: &Path, to: &Path, limits: Limits) -> Result<(), UnpackError> {
    let mut zip = ZipArchive::new(File::open(package)?)?;
    if zip.len() > limits.files {
        return Err(UnpackError::TooLarge);
    }
    let mut left = limits.bytes;
    let mut seen = HashSet::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let name = entry.name()?.into_owned();
        let Some(path) = name.strip_prefix("extension/").filter(|p| !p.is_empty()) else {
            continue;
        };
        let refused = || UnpackError::Name(name.clone());
        let is_dir = path.ends_with('/');
        let path = path.strip_suffix('/').unwrap_or(path);
        let plain = |p: &str| !p.is_empty() && p != "." && p != "..";
        if path.contains(['\\', '\0']) || !path.split('/').all(plain) {
            return Err(refused());
        }
        // A link could lead the next file out of the folder; no package needs one.
        const KIND: u32 = 0o170000;
        let mode = entry.unix_mode().unwrap_or(0);
        if !matches!(mode & KIND, 0 | 0o100000 | 0o040000) {
            return Err(refused());
        }
        let out = to.join(path);
        if is_dir {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        // On a disk that ignores case, two such names are one file.
        if !seen.insert(path.to_lowercase()) {
            return Err(refused());
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // The size a package claims is not trusted: what comes out is counted.
        let mut file = File::options().write(true).create_new(true).open(&out)?;
        let written = io::copy(&mut (&mut entry).take(left.saturating_add(1)), &mut file)?;
        left = left.checked_sub(written).ok_or(UnpackError::TooLarge)?;
        file.flush()?;
        #[cfg(unix)]
        if mode & 0o111 != 0 {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o755))?;
        }
    }
    if seen.is_empty() {
        return Err(UnpackError::Empty);
    }
    Ok(())
}
