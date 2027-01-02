//! The program that runs extensions with code: VS Code's extension host and the Node it needs,
//! from VSCodium's build (MIT; Microsoft's own may not be passed on). It is fetched when the
//! first such extension is installed, so the app stays small for everybody else.
use crate::{
    Fetch, FetchError,
    gallery::{checksum, this_target},
};
use nv_process::{CancelToken, StreamEnd};
use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

/// A build, known by its checksum: what is unpacked and run is exactly this file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build {
    pub target: &'static str,
    pub version: &'static str,
    pub sha256: &'static str,
}

const VERSION: &str = "1.143.17232";

/// The checksums are those GitHub gives for the release's files.
const BUILDS: [Build; 2] = [
    Build {
        target: "darwin-arm64",
        version: VERSION,
        sha256: "b1bd3cf61c96adc18699bda6fb4ced8d92deabf0b49e71ec0f8f5a42aac1278d",
    },
    Build {
        target: "darwin-x64",
        version: VERSION,
        sha256: "e6b3c23e3cc43964bc7e73352c5122db918fc09aaea00c176e5e87f6b0692621",
    },
];

/// About what the download weighs, for the message about it.
pub const MEGABYTES: u64 = 80;
const LARGEST: u64 = 200 << 20;

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error("there is no program for extensions for this computer")]
    NoBuild,
    #[error("{0}")]
    Fetch(#[from] FetchError),
    #[error("the download of the program for extensions is damaged")]
    Checksum,
    #[error("the program for extensions could not be unpacked: {0}")]
    Unpack(String),
    #[error("{0}")]
    Io(#[from] io::Error),
}

impl Build {
    pub fn of_this_computer() -> Option<Build> {
        BUILDS.into_iter().find(|b| b.target == this_target())
    }

    fn url(&self) -> String {
        let Build {
            target, version, ..
        } = self;
        format!(
            "https://github.com/VSCodium/vscodium/releases/download/{version}/vscodium-reh-{target}-{version}.tar.gz"
        )
    }
}

/// Where the program is, once it is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runtime {
    pub node: PathBuf,
    /// The folder with VS Code's `out`.
    pub root: PathBuf,
}

/// Node, VS Code's code and the libraries it loads. The extensions VS Code brings along, a third
/// of the whole, are not used.
const WANTED: [&str; 5] = [
    "./node",
    "./out",
    "./node_modules",
    "./package.json",
    "./product.json",
];

impl Runtime {
    /// `build` below `dir`, when it was fetched before.
    pub fn find(dir: &Path, build: &Build) -> Option<Runtime> {
        let root = dir.join(build.version);
        let runtime = Runtime {
            node: root.join("node"),
            root,
        };
        let whole = runtime.node.is_file() && runtime.root.join("out/bootstrap-fork.js").is_file();
        whole.then_some(runtime)
    }

    /// Fetches `build` into `dir`, or finds it there. Older ones are removed.
    pub fn fetch(
        dir: &Path,
        build: &Build,
        fetch: &dyn Fetch,
        cancel: &CancelToken,
    ) -> Result<Runtime, RuntimeError> {
        if let Some(there) = Runtime::find(dir, build) {
            return Ok(there);
        }
        std::fs::create_dir_all(dir)?;
        let half = tempfile::Builder::new().prefix(".half-").tempdir_in(dir)?;
        let archive = half.path().join("archive");
        fetch.download(&build.url(), &archive, LARGEST, cancel)?;
        if checksum(&archive)? != build.sha256 {
            return Err(RuntimeError::Checksum);
        }
        let root = half.path().join("root");
        std::fs::create_dir(&root)?;
        unpack(&archive, &root, cancel)?;
        let place = dir.join(build.version);
        if place.exists() {
            // Not whole, or `find` had found it.
            std::fs::remove_dir_all(&place)?;
        }
        std::fs::rename(&root, &place)?;
        for old in std::fs::read_dir(dir)?.flatten() {
            let name = old.file_name();
            let ours = name
                .to_string_lossy()
                .starts_with(|c: char| c.is_ascii_digit());
            if ours && name != build.version {
                let _ = std::fs::remove_dir_all(old.path());
            }
        }
        Runtime::find(dir, build)
            .ok_or_else(|| RuntimeError::Unpack("it is not what was expected".into()))
    }
}

/// The system's `tar` takes the wanted files out. The archive is one we know by its checksum.
fn unpack(archive: &Path, to: &Path, cancel: &CancelToken) -> Result<(), RuntimeError> {
    let mut cmd = Command::new("/usr/bin/tar");
    cmd.arg("-xzf").arg(archive).args(WANTED);
    cmd.env_clear().current_dir(to);
    let time = Duration::from_secs(5 * 60);
    let out = nv_process::output_streaming(cmd, None, time, cancel, &mut |_| {})?;
    match out.end {
        StreamEnd::Exited(s) if s.success() => Ok(()),
        StreamEnd::Cancelled => Err(FetchError::Cancelled.into()),
        _ => {
            let said = String::from_utf8_lossy(&out.stderr);
            Err(RuntimeError::Unpack(said.trim().to_string()))
        }
    }
}
