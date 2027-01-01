//! Profile photos of commit authors, from GitHub: by the address GitHub gives an account, by
//! the user's own `gh` tool when it is signed in, or by GitHub's public list of commits. What
//! is asked is which account wrote a commit GitHub already has; no e-mail address is sent.
//! The pictures are kept in the cache folder.
use crate::{
    Repository,
    web::{Host, WebRepo},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime},
};

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PHOTO: u64 = 2_000_000;
/// How long a photo, and that somebody has none, is believed.
const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);
const KEEP_NONE: Duration = Duration::from_secs(7 * 24 * 3600);
/// People asked about in one go.
pub const BATCH: usize = 50;

/// Somebody whose photo is wanted, with a commit of theirs when one is known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    pub email: String,
    pub commit: Option<String>,
}

/// The programs that are used, and where the photos are kept.
#[derive(Clone, Debug)]
pub struct Tools {
    /// The user's GitHub tool; it signs its requests itself, and no token is read here.
    pub gh: Option<PathBuf>,
    pub curl: PathBuf,
    pub dir: PathBuf,
}

impl Tools {
    pub fn find() -> Option<Tools> {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let login = nv_shell_env::resolved().and_then(|e| e.get("PATH").cloned());
        let own = std::env::var_os("PATH");
        let paths = login.iter().map(|p| p.as_ref()).chain(own.as_deref());
        let dirs =
            nv_shell_env::search::search_dirs(paths, nv_shell_env::search::fallback_dirs(&home));
        Some(Tools {
            gh: nv_shell_env::search::find_in(
                dirs,
                Path::new("gh"),
                nv_shell_env::search::is_executable,
            ),
            curl: PathBuf::from("/usr/bin/curl"),
            dir: home.join("Library/Caches/notvscode/photos"),
        })
    }

    /// Tests never reach the user's tools: the fuse of the agents covers these as well.
    fn command(program: &Path) -> Command {
        let mut cmd = nv_shell_env::agent_fuse::agent_command(program);
        nv_shell_env::apply(&mut cmd);
        cmd.current_dir(nv_shell_env::neutral_dir());
        cmd
    }
}

fn file_of(dir: &Path, email: &str) -> PathBuf {
    // FNV-1a: the name must be the same in the next run.
    let hash = email.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    dir.join(format!("{hash:016x}"))
}

/// What the cache says of somebody: a photo, that there is none (an empty file), or nothing.
fn kept(file: &Path, now: SystemTime) -> Option<Option<PathBuf>> {
    let meta = std::fs::metadata(file).ok()?;
    let age = now
        .duration_since(meta.modified().ok()?)
        .unwrap_or_default();
    match meta.len() {
        0 => (age < KEEP_NONE).then_some(None),
        _ => (age < KEEP).then(|| Some(file.to_path_buf())),
    }
}

/// The photo behind an address GitHub gives (`123+name@users.noreply.github.com`).
fn by_address(email: &str) -> Option<String> {
    let name = email.strip_suffix("@users.noreply.github.com")?;
    let (id, login) = match name.split_once('+') {
        Some((id, login)) => (Some(id), login),
        None => (None, name),
    };
    match id {
        Some(id) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) => Some(format!(
            "https://avatars.githubusercontent.com/u/{id}?s=64&v=4"
        )),
        _ => {
            let fine = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
            (!login.is_empty() && login.bytes().all(fine))
                .then(|| format!("https://github.com/{login}.png?size=64"))
        }
    }
}

/// Only GitHub's own picture server is asked for a picture an answer names.
fn is_photo_url(url: &str) -> bool {
    url.starts_with("https://avatars.githubusercontent.com/")
        && url.bytes().all(|b| b.is_ascii_graphic())
}

/// `owner` and `name` of a repository on github.com.
fn on_github(web: &WebRepo) -> Option<(&str, &str)> {
    if web.host != Host::GitHub {
        return None;
    }
    let (owner, name) = web
        .url
        .strip_prefix("https://github.com/")?
        .split_once('/')?;
    let fine = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    (fine(owner) && fine(name)).then_some((owner, name))
}

fn is_hash(text: &str) -> bool {
    text.len() >= 40 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// One question for the accounts of many commits.
fn query(hashes: &[&str]) -> String {
    let mut q =
        String::from("query($owner:String!,$name:String!){repository(owner:$owner,name:$name){");
    for (n, hash) in hashes.iter().enumerate() {
        q.push_str(&format!(
            "c{n}:object(oid:\"{hash}\"){{...on Commit{{author{{user{{avatarUrl(size:64)}}}}}}}}"
        ));
    }
    q.push_str("}}");
    q
}

/// The photo of each commit's author, by the commit's place; `Some(None)` for an author
/// without an account. A commit GitHub does not have says nothing.
fn read_answer(json: &[u8], count: usize) -> Option<Vec<Option<Option<String>>>> {
    let all: serde_json::Value = serde_json::from_slice(json).ok()?;
    let repo = all.get("data")?.get("repository")?.as_object()?;
    Some(
        (0..count)
            .map(|n| {
                let author = repo.get(&format!("c{n}"))?.get("author")?.as_object()?;
                let url = author
                    .get("user")?
                    .get("avatarUrl")
                    .and_then(|u| u.as_str());
                Some(url.map(str::to_string))
            })
            .collect(),
    )
}

/// By e-mail address, from GitHub's public list of commits. The pictures' size is asked for.
fn read_list(json: &[u8]) -> HashMap<String, Option<String>> {
    let all: serde_json::Value = serde_json::from_slice(json).unwrap_or_default();
    let mut out = HashMap::new();
    for row in all.as_array().into_iter().flatten() {
        let Some(email) = row["commit"]["author"]["email"].as_str() else {
            continue;
        };
        let url = row["author"]["avatar_url"].as_str().map(|u| {
            let joint = if u.contains('?') { '&' } else { '?' };
            format!("{u}{joint}s=64")
        });
        out.insert(email.to_lowercase(), url);
    }
    out
}

fn run(cmd: Command) -> Option<Vec<u8>> {
    let out = nv_process::output(cmd, TIMEOUT).ok()?;
    out.status.success().then_some(out.stdout)
}

fn curl(tools: &Tools) -> Command {
    let mut cmd = Tools::command(&tools.curl);
    // `-q` first: the user's `.curlrc` has no say here.
    cmd.args(["-q", "--silent", "--fail", "--location"]);
    cmd.args(["--proto", "=https", "--proto-redir", "=https"]);
    cmd.args(["--max-time", "20"]);
    cmd
}

/// PNG, JPEG, GIF or WebP: nothing else becomes a file that is drawn.
fn is_picture(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || bytes.starts_with(b"GIF8")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
}

/// Downloads `urls` into the files beside them, side by side.
fn download(tools: &Tools, urls: &[(String, PathBuf)]) {
    if urls.is_empty() || std::fs::create_dir_all(&tools.dir).is_err() {
        return;
    }
    let part = |file: &Path| file.with_extension(format!("{}.part", std::process::id()));
    let mut cmd = curl(tools);
    cmd.args(["--parallel", "--max-filesize", &MAX_PHOTO.to_string()]);
    for (url, file) in urls {
        cmd.arg("--output").arg(part(file)).arg("--url").arg(url);
    }
    // One that fails does not stop the others: each file is looked at by itself.
    let _ = nv_process::output(cmd, TIMEOUT);
    for (_, file) in urls {
        let part = part(file);
        let fine = std::fs::read(&part).is_ok_and(|b| is_picture(&b));
        if !(fine && std::fs::rename(&part, file).is_ok()) {
            let _ = std::fs::remove_file(&part);
        }
    }
}

/// The photos of `wants`, from the cache or from GitHub. Whoever has none, or could not be
/// asked about, is not in the answer. Blocks: run it off the UI thread.
pub fn photos(repo: &Repository, tools: &Tools, wants: &[Want]) -> Vec<(String, PathBuf)> {
    let now = SystemTime::now();
    let mut found = Vec::new();
    let mut get: Vec<(String, PathBuf)> = Vec::new();
    let mut ask: Vec<Want> = Vec::new();
    for want in wants {
        let email = want.email.trim().to_lowercase();
        let file = file_of(&tools.dir, &email);
        match kept(&file, now) {
            Some(photo) => found.extend(photo.map(|p| (email, p))),
            None => match by_address(&email) {
                Some(url) => get.push((url, file)),
                None => ask.push(Want {
                    email,
                    commit: want.commit.clone(),
                }),
            },
        }
    }
    let web = repo.web();
    if let Some((owner, name)) = web.as_ref().and_then(on_github)
        && !ask.is_empty()
    {
        let none = |email: &str| {
            let _ = std::fs::create_dir_all(&tools.dir);
            let _ = std::fs::write(file_of(&tools.dir, email), b"");
        };
        repo.commits_of(&mut ask);
        for some in ask.chunks(BATCH) {
            let known: Vec<(&str, &str)> = some
                .iter()
                .filter_map(|w| Some((w.email.as_str(), w.commit.as_deref()?)))
                .filter(|(_, hash)| is_hash(hash))
                .collect();
            let hashes: Vec<&str> = known.iter().map(|(_, h)| *h).collect();
            let answer = (!hashes.is_empty())
                .then(|| by_gh(tools, owner, name, &hashes))
                .flatten();
            let Some(answer) = answer else {
                // Without `gh`, or signed out: a public repository tells everybody.
                let mut cmd = curl(tools);
                cmd.arg("--url").arg(format!(
                    "https://api.github.com/repos/{owner}/{name}/commits?per_page=100"
                ));
                let all = run(cmd).map_or_else(HashMap::new, |json| read_list(&json));
                for w in &ask {
                    match all.get(&w.email) {
                        Some(Some(url)) if is_photo_url(url) => {
                            get.push((url.clone(), file_of(&tools.dir, &w.email)))
                        }
                        Some(None) => none(&w.email),
                        _ => {}
                    }
                }
                break;
            };
            for ((email, _), url) in known.iter().zip(answer) {
                match url {
                    Some(Some(url)) if is_photo_url(&url) => {
                        get.push((url, file_of(&tools.dir, email)))
                    }
                    Some(None) => none(email),
                    _ => {}
                }
            }
        }
    }
    for some in get.chunks(BATCH) {
        download(tools, some);
    }
    let asked = wants.iter().map(|w| w.email.trim().to_lowercase());
    for email in asked {
        let file = file_of(&tools.dir, &email);
        // An old photo is better than none when GitHub cannot be reached.
        let there = std::fs::metadata(&file).is_ok_and(|m| m.len() > 0);
        if there && !found.iter().any(|(e, _)| *e == email) {
            found.push((email, file));
        }
    }
    found
}

fn by_gh(
    tools: &Tools,
    owner: &str,
    name: &str,
    hashes: &[&str],
) -> Option<Vec<Option<Option<String>>>> {
    let mut cmd = Tools::command(tools.gh.as_ref()?);
    cmd.env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .args(["api", "graphql", "--hostname", "github.com"])
        .arg("-f")
        .arg(format!("owner={owner}"))
        .arg("-f")
        .arg(format!("name={name}"))
        .arg("-f")
        .arg(format!("query={}", query(hashes)));
    read_answer(&run(cmd)?, hashes.len())
}

impl Repository {
    /// The repository's page on its host, from `origin` or the first remote.
    pub fn web(&self) -> Option<WebRepo> {
        let all = self.remotes().ok()?;
        let first = all.iter().find(|r| r.name == "origin").or(all.first())?;
        WebRepo::of(first.fetch_url.as_deref().or(first.push_url.as_deref())?)
    }

    /// Finds a commit for each of `wants` that has none, in one pass over the log.
    fn commits_of(&self, wants: &mut [Want]) {
        if wants.iter().all(|w| w.commit.is_some()) {
            return;
        }
        let args = ["log", "--all", "-n", "20000", "--format=%H %aE", "--"];
        let Ok(out) = self.git(&args) else { return };
        let text = String::from_utf8_lossy(&out).to_lowercase();
        let mut first: HashMap<&str, &str> = HashMap::new();
        for (hash, email) in text.lines().filter_map(|l| l.split_once(' ')) {
            first.entry(email).or_insert(hash);
        }
        for w in wants.iter_mut().filter(|w| w.commit.is_none()) {
            w.commit = first.get(w.email.as_str()).map(|h| h.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_addresses_name_their_photo() {
        let of = |e: &str| by_address(e);
        assert_eq!(
            of("583231+octocat@users.noreply.github.com").as_deref(),
            Some("https://avatars.githubusercontent.com/u/583231?s=64&v=4")
        );
        assert_eq!(
            of("octocat@users.noreply.github.com").as_deref(),
            Some("https://github.com/octocat.png?size=64")
        );
        assert_eq!(of("a/../b@users.noreply.github.com"), None);
        assert_eq!(of("someone@example.com"), None);
    }

    #[test]
    fn only_github_is_asked_and_only_its_picture_server() {
        let web = |url: &str| WebRepo::of(url).unwrap();
        assert_eq!(on_github(&web("git@github.com:o/n.git")), Some(("o", "n")));
        assert_eq!(on_github(&web("https://github.example.com/o/n")), None);
        assert_eq!(on_github(&web("https://gitlab.com/o/n")), None);
        assert!(is_photo_url(
            "https://avatars.githubusercontent.com/u/1?v=4"
        ));
        assert!(!is_photo_url(
            "https://avatars.githubusercontent.com.evil.example/u/1"
        ));
        assert!(!is_photo_url("file:///etc/passwd"));
    }

    #[test]
    fn an_answer_tells_no_account_from_no_commit() {
        let json = br#"{"data":{"repository":{"c0":{"author":{"user":{"avatarUrl":"https://avatars.githubusercontent.com/u/1"}}},"c1":{"author":{"user":null}},"c2":null}}}"#;
        let all = read_answer(json, 3).unwrap();
        assert!(all[0].as_ref().unwrap().is_some());
        assert_eq!(all[1], Some(None));
        assert_eq!(all[2], None);
        assert_eq!(read_answer(b"{\"data\":{\"repository\":null}}", 1), None);
    }

    #[test]
    fn the_public_list_is_read_by_address() {
        let json = br#"[{"commit":{"author":{"email":"A@x.org"}},"author":{"avatar_url":"https://avatars.githubusercontent.com/u/1?v=4"}},{"commit":{"author":{"email":"b@x.org"}},"author":null}]"#;
        let all = read_list(json);
        assert_eq!(
            all["a@x.org"].as_deref(),
            Some("https://avatars.githubusercontent.com/u/1?v=4&s=64")
        );
        assert_eq!(all["b@x.org"], None);
    }
}
