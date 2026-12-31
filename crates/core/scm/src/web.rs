//! Pages of a repository's host: GitHub, GitLab, Bitbucket, Azure DevOps and Gitea (Codeberg),
//! worked out from a remote's address. Nothing is asked of the host.
use std::ops::RangeInclusive;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    GitHub,
    GitLab,
    Bitbucket,
    Azure,
    Gitea,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebRepo {
    pub host: Host,
    /// `https://github.com/owner/name`.
    pub url: String,
}

/// Text in a URL's path; `/` stays.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/@+".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `(host, path)` of `git@host:path`, `ssh://git@host:22/path` and `https://user@host/path`.
fn split(remote: &str) -> Option<(String, String)> {
    let remote = remote.trim();
    let (authority, path) = match remote.split_once("://") {
        Some(("http" | "https" | "ssh" | "git", rest)) => rest.split_once('/')?,
        Some(_) => return None,
        None => {
            let (authority, path) = remote.split_once(':')?;
            // `C:\…` and `./a:b` are no hosts.
            if authority.contains('/') || !authority.contains('.') {
                return None;
            }
            (authority, path)
        }
    };
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?.to_ascii_lowercase();
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let fine = |s: &str| !s.is_empty() && !s.contains(['?', '#', ' ', '"', '<', '\\']);
    (fine(&host) && fine(path)).then(|| (host, path.to_string()))
}

impl WebRepo {
    pub fn of(remote: &str) -> Option<WebRepo> {
        let (host, path) = split(remote)?;
        let is = |name: &str| host.split('.').any(|part| part.contains(name));
        if host == "ssh.dev.azure.com" {
            // `v3/org/project/repo`.
            let mut p = path.strip_prefix("v3/")?.splitn(3, '/');
            let (org, project, repo) = (p.next()?, p.next()?, p.next()?);
            return Some(WebRepo {
                host: Host::Azure,
                url: format!("https://dev.azure.com/{org}/{project}/_git/{repo}"),
            });
        }
        let kind = if is("github") {
            Host::GitHub
        } else if is("gitlab") {
            Host::GitLab
        } else if is("bitbucket") {
            Host::Bitbucket
        } else if host == "dev.azure.com" {
            Host::Azure
        } else if is("gitea") || is("codeberg") || is("forgejo") {
            Host::Gitea
        } else {
            return None;
        };
        Some(WebRepo {
            host: kind,
            url: format!("https://{host}/{path}"),
        })
    }

    pub fn name(&self) -> &'static str {
        match self.host {
            Host::GitHub => "GitHub",
            Host::GitLab => "GitLab",
            Host::Bitbucket => "Bitbucket",
            Host::Azure => "Azure DevOps",
            Host::Gitea => "Gitea",
        }
    }

    pub fn commit(&self, hash: &str) -> String {
        let part = match self.host {
            Host::GitLab => "-/commit",
            Host::Bitbucket => "commits",
            _ => "commit",
        };
        format!("{}/{part}/{hash}", self.url)
    }

    pub fn branch(&self, name: &str) -> String {
        let name = encode(name);
        match self.host {
            Host::GitHub => format!("{}/tree/{name}", self.url),
            Host::GitLab => format!("{}/-/tree/{name}", self.url),
            Host::Bitbucket => format!("{}/branch/{name}", self.url),
            Host::Azure => format!("{}?version=GB{name}", self.url),
            Host::Gitea => format!("{}/src/branch/{name}", self.url),
        }
    }

    /// `path` as `commit` has it, at `lines` (from 1): a link that keeps meaning the same.
    pub fn file(&self, path: &str, commit: &str, lines: Option<RangeInclusive<u32>>) -> String {
        let path = encode(path);
        let (a, b) = lines.map_or((0, 0), |l| (*l.start(), *l.end()));
        let base = match self.host {
            Host::GitHub => format!("{}/blob/{commit}/{path}", self.url),
            Host::GitLab => format!("{}/-/blob/{commit}/{path}", self.url),
            Host::Bitbucket => format!("{}/src/{commit}/{path}", self.url),
            Host::Azure => format!("{}?path=/{path}&version=GC{commit}", self.url),
            Host::Gitea => format!("{}/src/commit/{commit}/{path}", self.url),
        };
        if a == 0 {
            return base;
        }
        let one = a == b;
        match self.host {
            Host::GitHub | Host::Gitea if one => format!("{base}#L{a}"),
            Host::GitHub | Host::Gitea => format!("{base}#L{a}-L{b}"),
            Host::GitLab if one => format!("{base}#L{a}"),
            Host::GitLab => format!("{base}#L{a}-{b}"),
            Host::Bitbucket if one => format!("{base}#lines-{a}"),
            Host::Bitbucket => format!("{base}#lines-{a}:{b}"),
            Host::Azure => format!(
                "{base}&line={a}&lineEnd={}&lineStartColumn=1&lineEndColumn=1",
                b + 1
            ),
        }
    }

    /// The page that starts a pull request from `branch`.
    pub fn new_pull_request(&self, branch: &str) -> String {
        let name = encode(branch);
        match self.host {
            Host::GitHub => format!("{}/compare/{name}?expand=1", self.url),
            Host::GitLab => format!(
                "{}/-/merge_requests/new?merge_request%5Bsource_branch%5D={name}",
                self.url
            ),
            Host::Bitbucket => format!("{}/pull-requests/new?source={name}", self.url),
            Host::Azure => format!("{}/pullrequestcreate?sourceRef={name}", self.url),
            Host::Gitea => format!("{}/compare/{name}", self.url),
        }
    }

    /// The page of issue or pull request `number`.
    pub fn issue(&self, number: &str) -> Option<String> {
        match self.host {
            Host::GitHub | Host::Gitea => Some(format!("{}/issues/{number}", self.url)),
            Host::GitLab => Some(format!("{}/-/issues/{number}", self.url)),
            Host::Bitbucket => Some(format!("{}/pull-requests/{number}", self.url)),
            Host::Azure => None,
        }
    }
}
