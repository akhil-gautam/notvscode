//! Looking a program up on a `PATH`: the one implementation the agents, the language
//! servers and the terminals share. Which `PATH` to look on (the login shell's, the
//! process's, a fallback list) is the caller's; this is the part that does not differ.
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

/// The folders where installers put the tools a developer runs (rustup, Go, npm, pip,
/// Volta, Bun, the agents' own installers), under `home`, then Homebrew's and the system's,
/// for when the shell's `PATH` does not say.
pub fn fallback_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = [
        ".local/bin",
        ".claude/local",
        ".opencode/bin",
        ".bun/bin",
        ".npm-global/bin",
        ".cargo/bin",
        "go/bin",
        ".volta/bin",
    ]
    .iter()
    .map(|d| home.join(d))
    .collect();
    dirs.extend(
        ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"]
            .iter()
            .map(PathBuf::from),
    );
    dirs
}

/// The folders of the `PATH`-style lists, earlier ones first, then `extra`: no empty entry
/// (it would mean the current folder) and none twice.
pub fn search_dirs<'a>(
    paths: impl IntoIterator<Item = &'a OsStr>,
    extra: impl IntoIterator<Item = PathBuf>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for dir in paths
        .into_iter()
        .flat_map(std::env::split_paths)
        .chain(extra)
    {
        if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// A regular file with an execute bit.
pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The first of `dirs` that has `program` as a file `accept` takes.
pub fn find_in(
    dirs: impl IntoIterator<Item = PathBuf>,
    program: &Path,
    accept: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    dirs.into_iter()
        .map(|d| d.join(program))
        .find(|p| accept(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_keep_their_order_without_empties_or_repeats() {
        let a = OsStr::new("/a:/b::/a");
        let b = OsStr::new("/c:/b");
        let dirs = search_dirs([a, b], [PathBuf::from("/d"), PathBuf::from("/a")]);
        assert_eq!(
            dirs,
            ["/a", "/b", "/c", "/d"].map(PathBuf::from),
            "an empty entry means the current folder and is dropped"
        );
    }

    #[test]
    fn the_fallback_has_the_usual_install_folders() {
        let dirs = fallback_dirs(Path::new("/home/x"));
        for d in [
            "/home/x/.cargo/bin",
            "/home/x/go/bin",
            "/home/x/.local/bin",
            "/home/x/.npm-global/bin",
            "/home/x/.volta/bin",
            "/home/x/.bun/bin",
            "/opt/homebrew/bin",
            "/usr/local/bin",
        ] {
            assert!(dirs.contains(&PathBuf::from(d)), "{d}");
        }
    }

    #[test]
    fn a_program_is_found_in_the_first_folder_that_has_it() {
        use std::os::unix::fs::PermissionsExt;
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        for dir in [&one, &two] {
            let p = dir.path().join("tool");
            std::fs::write(&p, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let plain = one.path().join("plain");
        std::fs::write(&plain, "text").unwrap();
        let dirs = || vec![one.path().to_path_buf(), two.path().to_path_buf()];
        assert_eq!(
            find_in(dirs(), Path::new("tool"), is_executable),
            Some(one.path().join("tool"))
        );
        assert_eq!(find_in(dirs(), Path::new("plain"), is_executable), None);
        assert_eq!(
            find_in(dirs(), Path::new("plain"), |p| p.is_file()),
            Some(plain)
        );
        assert_eq!(find_in(dirs(), Path::new("missing"), is_executable), None);
    }
}
