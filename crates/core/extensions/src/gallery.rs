//! Open VSX, the store anybody's editor may use (Microsoft's own is for its products only).
use crate::{ExtensionId, runs_on};
use nv_process::{CancelToken, StreamEnd, output_streaming_capped};
use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const STORE: &str = "https://open-vsx.org/";
/// The store's list of extensions that were found to do harm.
const HARMFUL: &str = "https://raw.githubusercontent.com/open-vsx/publish-extensions/master/extension-control/extensions.json";

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("cancelled")]
    Cancelled,
    #[error("the extension store could not be reached: {0}")]
    Failed(String),
}

/// How answers and files come from the net; tests give their own.
pub trait Fetch: Send + Sync {
    fn get(&self, url: &str, cancel: &CancelToken) -> Result<Vec<u8>, FetchError>;
    fn download(
        &self,
        url: &str,
        to: &Path,
        most: u64,
        cancel: &CancelToken,
    ) -> Result<(), FetchError>;
    /// Downloads many small files; one that fails is not there afterwards.
    fn download_all(&self, files: &[(String, PathBuf)], most: u64) {
        for (url, to) in files {
            if self.download(url, to, most, &CancelToken::new()).is_err() {
                let _ = std::fs::remove_file(to);
            }
        }
    }
}

/// The system's `curl`, which knows the Mac's proxies and certificates.
pub struct Curl {
    pub program: PathBuf,
}

impl Default for Curl {
    fn default() -> Self {
        Curl {
            program: "/usr/bin/curl".into(),
        }
    }
}

const ANSWER: u64 = 16 << 20;

impl Curl {
    /// `curl` with what every call has in common.
    fn command(&self, most: u64) -> Command {
        // The fuse of the agents keeps tests from the net too.
        let mut cmd = nv_shell_env::agent_fuse::agent_command(&self.program);
        nv_shell_env::apply(&mut cmd);
        cmd.current_dir(nv_shell_env::neutral_dir());
        // `-q` first: the user's `.curlrc` has no say here.
        cmd.args(["-q", "--silent", "--show-error", "--fail", "--location"])
            .args(["--proto", "=https", "--proto-redir", "=https"])
            .args(["--max-redirs", "5", "--connect-timeout", "15"])
            // A dead connection ends; a slow one may take its time.
            .args(["--speed-limit", "200", "--speed-time", "30"])
            .args(["--max-filesize", &most.to_string()]);
        cmd
    }

    fn run(
        &self,
        url: &str,
        most: u64,
        time: Duration,
        to: Option<&Path>,
        cancel: &CancelToken,
    ) -> Result<Vec<u8>, FetchError> {
        let mut cmd = self.command(most);
        if let Some(to) = to {
            cmd.arg("--output").arg(to);
        }
        cmd.arg("--url").arg(url);
        let keep = usize::try_from(most).unwrap_or(usize::MAX);
        let keep = if to.is_some() { 64 * 1024 } else { keep };
        let out = output_streaming_capped(cmd, None, time, cancel, keep, &mut |_| {})
            .map_err(|e| FetchError::Failed(e.to_string()))?;
        match out.end {
            StreamEnd::Cancelled => Err(FetchError::Cancelled),
            StreamEnd::TimedOut => Err(FetchError::Failed("it took too long".into())),
            StreamEnd::Exited(s) if s.success() && !out.truncated => Ok(out.stdout),
            StreamEnd::Exited(_) => {
                let said = String::from_utf8_lossy(&out.stderr);
                let said = said.lines().last().unwrap_or("no answer").trim();
                Err(FetchError::Failed(said.to_string()))
            }
        }
    }
}

impl Fetch for Curl {
    fn get(&self, url: &str, cancel: &CancelToken) -> Result<Vec<u8>, FetchError> {
        self.run(url, ANSWER, Duration::from_secs(40), None, cancel)
    }

    fn download(
        &self,
        url: &str,
        to: &Path,
        most: u64,
        cancel: &CancelToken,
    ) -> Result<(), FetchError> {
        let time = Duration::from_secs(30 * 60);
        self.run(url, most, time, Some(to), cancel).map(drop)
    }

    fn download_all(&self, files: &[(String, PathBuf)], most: u64) {
        let mut cmd = self.command(most);
        cmd.args(["--parallel", "--parallel-max", "8"]);
        for (url, to) in files {
            cmd.arg("--output").arg(to).arg("--url").arg(url);
        }
        // Each file is looked at by itself afterwards.
        let _ = nv_process::output(cmd, Duration::from_secs(60));
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GalleryError {
    #[error("{0}")]
    Fetch(#[from] FetchError),
    #[error("the extension store's answer was not understood")]
    Answer,
    #[error("{0} is not in the store")]
    Unknown(ExtensionId),
    #[error("no version of {0} runs here")]
    NoVersion(ExtensionId),
    #[error("{0} was reported as harmful and is not installed")]
    Harmful(ExtensionId),
    #[error("the download of {0} is damaged")]
    Checksum(ExtensionId),
    #[error("{0}")]
    Io(#[from] io::Error),
}

/// A line of the search results.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub id: ExtensionId,
    pub display_name: String,
    pub description: String,
    pub version: String,
    pub downloads: u64,
    pub rating: Option<f64>,
    /// The publisher's name is confirmed by the store.
    pub verified: bool,
    pub deprecated: bool,
    pub icon: Option<String>,
}

/// A version that can be installed.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub id: ExtensionId,
    pub version: Version,
    pub pre_release: bool,
    pub verified: bool,
    pub depends_on: Vec<ExtensionId>,
    pub pack: Vec<ExtensionId>,
    pub readme: Option<String>,
    package: String,
    checksum: String,
}

pub struct Gallery {
    fetch: Box<dyn Fetch>,
    /// Of this computer, such as `darwin-arm64`.
    target: &'static str,
    /// The VS Code version extensions see.
    ours: Version,
}

/// The store's name for this computer.
pub fn this_target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", _) => "darwin-x64",
        (_, "aarch64") => "linux-arm64",
        _ => "linux-x64",
    }
}

/// An address of the store's own; any other in an answer is not followed.
fn store_url(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|u| u.starts_with(STORE))
        .map(str::to_string)
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn id_of(e: &Value) -> Option<ExtensionId> {
    ExtensionId::new(e["namespace"].as_str()?, e["name"].as_str()?)
}

/// The most extensions one install may bring along.
const MOST_TOGETHER: usize = 60;
const LARGEST_PACKAGE: u64 = 600 << 20;
const LARGEST_PICTURE: u64 = 2 << 20;

/// PNG, JPEG, GIF or WebP: nothing else becomes a file that is drawn.
fn is_picture(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF8")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
}

/// The category a search has (`category:formatters`, `@category:"programming languages"`) as
/// the store calls it, and the rest of the search.
fn category_of(text: &str) -> (Option<String>, String) {
    let at = text.find("category:").filter(|&at| {
        let before = text[..at].trim_end_matches('@');
        before.is_empty() || before.ends_with(' ')
    });
    let Some(at) = at else {
        return (None, text.to_string());
    };
    let rest = &text[at + "category:".len()..];
    let (name, rest) = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
        None => rest.split_once(' ').unwrap_or((rest, "")),
    };
    // `Programming Languages`, `SCM Providers`.
    let word = |w: &str| {
        let mut letters = w.chars();
        let first = letters.next().into_iter().flat_map(char::to_uppercase);
        first.chain(letters).collect::<String>()
    };
    let words: Vec<String> = name.split_whitespace().map(word).collect();
    let others = format!(
        "{} {}",
        text[..at].trim_end_matches('@').trim(),
        rest.trim()
    );
    (
        Some(words.join(" ")).filter(|c| !c.is_empty()),
        others.trim().to_string(),
    )
}

impl Gallery {
    pub fn new(fetch: Box<dyn Fetch>, target: &'static str, ours: Version) -> Gallery {
        Gallery {
            fetch,
            target,
            ours,
        }
    }

    /// What fetches for the store, for other downloads.
    pub fn net(&self) -> &dyn Fetch {
        &*self.fetch
    }

    pub fn version(&self) -> &Version {
        &self.ours
    }

    fn json(&self, url: &str, cancel: &CancelToken) -> Result<Value, GalleryError> {
        let bytes = self.fetch.get(url, cancel)?;
        serde_json::from_slice(&bytes).map_err(|_| GalleryError::Answer)
    }

    /// What the store has for `text`; the most used ones for an empty text.
    pub fn search(
        &self,
        text: &str,
        offset: usize,
        cancel: &CancelToken,
    ) -> Result<Vec<Found>, GalleryError> {
        let (category, text) = category_of(text.trim());
        let by = if text.is_empty() {
            "downloadCount"
        } else {
            "relevance"
        };
        let url = format!(
            "{STORE}api/-/search?query={}&size=50&offset={offset}&sortBy={by}&sortOrder=desc{}",
            encode(&text),
            category.map_or(String::new(), |c| format!("&category={}", encode(&c)))
        );
        let answer = self.json(&url, cancel)?;
        let list = answer["extensions"]
            .as_array()
            .ok_or(GalleryError::Answer)?;
        Ok(list.iter().filter_map(found).collect())
    }

    /// The newest version of `id` that runs here: a finished one if there is any.
    pub fn release(&self, id: &ExtensionId, cancel: &CancelToken) -> Result<Release, GalleryError> {
        let mut any = false;
        let mut best: Option<Release> = None;
        for target in [self.target, "universal"] {
            let answer = self.json(
                &format!(
                    "{STORE}api/v2/-/query?extensionId={id}&targetPlatform={target}&includeAllVersions=true&size=100"
                ),
                cancel,
            )?;
            for e in answer["extensions"]
                .as_array()
                .ok_or(GalleryError::Answer)?
            {
                any = true;
                let engine = e["engines"]["vscode"].as_str().unwrap_or("*");
                if !runs_on(engine, &self.ours) {
                    continue;
                }
                let Some(r) = release(e).filter(|r| r.id == *id) else {
                    continue;
                };
                let rank = |r: &Release| (!r.pre_release, r.version.clone());
                // The first of two equal ones is for this very computer.
                if best.as_ref().is_none_or(|b| rank(&r) > rank(b)) {
                    best = Some(r);
                }
            }
        }
        best.ok_or_else(|| match any {
            true => GalleryError::NoVersion(id.clone()),
            false => GalleryError::Unknown(id.clone()),
        })
    }

    /// `id` and everything it needs that is not in `have`, what is needed first.
    pub fn plan(
        &self,
        id: &ExtensionId,
        have: &HashSet<ExtensionId>,
        cancel: &CancelToken,
    ) -> Result<Vec<Release>, GalleryError> {
        let harmful = self.harmful(cancel)?;
        let mut asked = HashSet::new();
        let mut plan: Vec<Release> = Vec::new();
        let mut next = vec![id.clone()];
        while let Some(one) = next.pop() {
            if one.is_builtin() || !asked.insert(one.clone()) {
                continue;
            }
            if asked.len() > MOST_TOGETHER {
                return Err(GalleryError::Answer);
            }
            if harmful.contains(&one.key()) {
                return Err(GalleryError::Harmful(one));
            }
            let r = self.release(&one, cancel)?;
            let more = r.depends_on.iter().chain(&r.pack);
            next.extend(more.filter(|d| !have.contains(d)).cloned());
            plan.push(r);
        }
        plan.reverse();
        Ok(plan)
    }

    /// Without the list nothing is known to be harmful, and installing goes on, as in VS Code.
    fn harmful(&self, cancel: &CancelToken) -> Result<HashSet<String>, GalleryError> {
        let json = match self.json(HARMFUL, cancel) {
            Ok(json) => json,
            Err(GalleryError::Fetch(FetchError::Cancelled)) => {
                return Err(FetchError::Cancelled.into());
            }
            Err(e) => {
                tracing::warn!(%e, "the list of harmful extensions could not be read");
                return Ok(HashSet::new());
            }
        };
        let list = json["malicious"].as_array().into_iter().flatten();
        Ok(list
            .filter_map(|v| Some(v.as_str()?.to_ascii_lowercase()))
            .collect())
    }

    /// Downloads the package of `release` to `to` and checks it against the store's checksum.
    pub fn download(
        &self,
        release: &Release,
        to: &Path,
        cancel: &CancelToken,
    ) -> Result<(), GalleryError> {
        let sum = self.fetch.get(&release.checksum, cancel)?;
        let sum = String::from_utf8_lossy(&sum);
        let sum = sum.split_whitespace().next().unwrap_or_default();
        self.fetch
            .download(&release.package, to, LARGEST_PACKAGE, cancel)?;
        if sum.len() != 64 || !sum.eq_ignore_ascii_case(&checksum(to)?) {
            return Err(GalleryError::Checksum(release.id.clone()));
        }
        Ok(())
    }

    /// The pictures at `urls`, kept in `dir` from then on. One that is not there, or is no
    /// picture, is left out.
    pub fn pictures(&self, urls: &[String], dir: &Path) -> Vec<(String, PathBuf)> {
        if std::fs::create_dir_all(dir).is_err() {
            return Vec::new();
        }
        let file = |url: &String| dir.join(&format!("{:x}", Sha256::digest(url))[..32]);
        let missing: Vec<(String, PathBuf)> = urls
            .iter()
            .filter(|u| u.starts_with(STORE) && !file(u).is_file())
            .map(|u| (u.clone(), file(u).with_extension("part")))
            .collect();
        for some in missing.chunks(50) {
            self.fetch.download_all(some, LARGEST_PICTURE);
        }
        for (url, part) in &missing {
            if std::fs::read(part).is_ok_and(|b| is_picture(&b)) {
                let _ = std::fs::rename(part, file(url));
            } else {
                let _ = std::fs::remove_file(part);
            }
        }
        let there = urls.iter().map(|u| (u.clone(), file(u)));
        there.filter(|(_, f)| f.is_file()).collect()
    }

    /// The text of the store's page for `release`, in Markdown.
    pub fn readme(
        &self,
        release: &Release,
        cancel: &CancelToken,
    ) -> Result<Option<String>, GalleryError> {
        let Some(url) = &release.readme else {
            return Ok(None);
        };
        let bytes = self.fetch.get(url, cancel)?;
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }
}

/// SHA-256 of a file, in hex.
pub fn checksum(file: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(file)?, &mut hash)?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn found(e: &Value) -> Option<Found> {
    let id = id_of(e)?;
    let name = e["displayName"].as_str().map(str::trim);
    Some(Found {
        display_name: name.filter(|s| !s.is_empty()).unwrap_or(id.name()).into(),
        description: e["description"].as_str().unwrap_or_default().trim().into(),
        version: e["version"].as_str().unwrap_or_default().into(),
        downloads: e["downloadCount"].as_u64().unwrap_or(0),
        rating: e["averageRating"].as_f64(),
        verified: e["verified"] == true,
        deprecated: e["deprecated"] == true,
        icon: store_url(&e["files"]["icon"]),
        id,
    })
}

fn release(e: &Value) -> Option<Release> {
    let ids = |key: &str| -> Vec<ExtensionId> {
        let list = e[key].as_array().into_iter().flatten();
        list.filter_map(|d| {
            let publisher = d["namespace"].as_str()?;
            ExtensionId::new(publisher, d["extension"].as_str()?)
        })
        .collect()
    };
    Some(Release {
        id: id_of(e)?,
        version: Version::parse(e["version"].as_str()?).ok()?,
        pre_release: e["preRelease"] == true,
        verified: e["verified"] == true,
        depends_on: ids("dependencies"),
        pack: ids("bundledExtensions"),
        readme: store_url(&e["files"]["readme"]),
        package: store_url(&e["files"]["download"])?,
        checksum: store_url(&e["files"]["sha256"])?,
    })
}
