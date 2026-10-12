//! `git clone`, as the git extension runs it (`Git.clone`, 1.141.0 bundle `extensions/git/dist/main.js`
//! offset 366942): the folder name from the URL, a free name when it is taken, git's own
//! `--progress` lines mapped to a percentage, and the error text with git's `Cloning` and
//! `ERROR:` decoration removed. The clone streams and can be cancelled, like the remote
//! operations, and is logged like them.
use crate::{Progress, REMOTE_TIMEOUT, ScmError, remote_ops::stream_git};
use regex::Regex;
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

#[derive(Clone, Debug, Default)]
pub struct CloneOptions {
    pub url: String,
    pub parent: PathBuf,
    pub target_name: Option<String>,
    pub recursive: bool,
    pub reference: Option<String>,
}

/// JavaScript's `encodeURI`: everything but letters, digits and ``;,/?:@&=+$-_.!~*'()#`` is
/// percent-encoded (UTF-8, so `%` itself becomes `%25`).
fn encode_uri(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || ";,/?:@&=+$-_.!~*'()#".contains(c) {
            out.push(c);
        } else {
            let mut buf = [0; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// JavaScript's `decodeURI`: `%XX` sequences that make valid UTF-8 are decoded, except those
/// of the reserved characters ``;/?:@&=+$,#``, which stay as written. A malformed sequence
/// makes `decodeURI` throw; the text is then kept as it is.
fn decode_uri(text: &str) -> String {
    fn hex(b: u8) -> Option<u8> {
        (b as char).to_digit(16).map(|d| d as u8)
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        let byte_at = |at: usize| -> Option<u8> {
            let (hi, lo) = (hex(*bytes.get(at + 1)?)?, hex(*bytes.get(at + 2)?)?);
            Some(hi * 16 + lo)
        };
        let Some(first) = byte_at(i) else {
            return text.to_string();
        };
        let len = match first {
            0x00..=0x7f => 1,
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf7 => 4,
            _ => return text.to_string(),
        };
        let mut raw = vec![first];
        for k in 1..len {
            match (bytes.get(i + 3 * k), byte_at(i + 3 * k)) {
                (Some(b'%'), Some(b @ 0x80..=0xbf)) => raw.push(b),
                _ => return text.to_string(),
            }
        }
        let Ok(decoded) = std::str::from_utf8(&raw) else {
            return text.to_string();
        };
        if len == 1 && ";/?:@&=+$,#".contains(decoded) {
            out.extend_from_slice(&bytes[i..i + 3]);
        } else {
            out.extend_from_slice(decoded.as_bytes());
        }
        i += 3 * len;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// The folder a clone of `url` goes to (`Git.clone`): `decodeURI(url)` with trailing `/`
/// removed, everything up to the last `/` or `\` removed and a trailing `.git` removed;
/// `repository` when nothing is left.
pub fn target_name_from_url(url: &str) -> String {
    let decoded = decode_uri(url);
    let trimmed = decoded.trim_end_matches('/');
    let tail = trimmed
        .rsplit_once(['/', '\\'])
        .map_or(trimmed, |(_, tail)| tail);
    let name = tail.strip_suffix(".git").unwrap_or(tail);
    if name.is_empty() {
        "repository".to_string()
    } else {
        name.to_string()
    }
}

/// `parent/name`, or with `-1`, `-2`, ... when that exists: VS Code's loop runs while `s < 20`
/// so the last name tried is `-19`, which is returned even when it exists too.
pub fn free_target(parent: &Path, name: &str) -> PathBuf {
    let mut chosen = name.to_string();
    let mut path = parent.join(&chosen);
    let mut s = 1;
    while s < 20 && path.exists() {
        chosen = format!("{name}-{s}");
        s += 1;
        path = parent.join(&chosen);
    }
    path
}

/// `["clone", url (encodeURI'd when it contains a space), dir, "--progress", "--recursive"?,
/// "--branch", ref?]`.
pub fn clone_args(o: &CloneOptions, dir: &Path) -> Vec<String> {
    let url = if o.url.contains(' ') {
        encode_uri(&o.url)
    } else {
        o.url.clone()
    };
    let mut args = vec![
        "clone".to_string(),
        url,
        dir.to_string_lossy().into_owned(),
        "--progress".to_string(),
    ];
    if o.recursive {
        args.push("--recursive".into());
    }
    if let Some(reference) = &o.reference {
        args.push("--branch".into());
        args.push(reference.clone());
    }
    args
}

static PHASES: LazyLock<[(Regex, u32, f64); 4]> = LazyLock::new(|| {
    let phase = |name: &str| Regex::new(&format!(r"(?i){name}:\s*(\d+)%")).expect("fixed");
    [
        (phase("Counting objects"), 0, 0.1),
        (phase("Compressing objects"), 10, 0.1),
        (phase("Receiving objects"), 20, 0.4),
        (phase("Resolving deltas"), 60, 0.4),
    ]
});

/// The progress (0..=100) after a line of git's stderr: `Counting objects: N%` is
/// `floor(N*0.1)`, `Compressing objects` `10+floor(N*0.1)`, `Receiving objects`
/// `20+floor(N*0.4)`, `Resolving deltas` `60+floor(N*0.4)`; a line that is none of them, or
/// that would go back, keeps `previous`.
pub fn progress_of(line: &str, previous: u32) -> u32 {
    for (pattern, base, scale) in PHASES.iter() {
        if let Some(c) = pattern.captures(line) {
            let percent: f64 = c[1].parse().unwrap_or(0.0);
            let value = base
                .saturating_add((percent * scale).floor() as u32)
                .min(100);
            return value.max(previous);
        }
    }
    previous
}

static CLONING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^Cloning.+$").expect("fixed"));
static ERROR_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ERROR:\s+").expect("fixed"));

/// The failed clone's stderr as `Git.clone` leaves it: the first `Cloning ...` line gone,
/// then a leading `ERROR:` gone, each followed by a trim.
fn clean_stderr(stderr: &str) -> String {
    let text = CLONING.replace(stderr, "").trim().to_string();
    ERROR_PREFIX.replace(&text, "").trim().to_string()
}

/// Clone `o.url` into `o.parent` (created when missing) and return the directory. A name
/// that is given is used as it is (git then refuses a non-empty directory); otherwise one
/// that is free (see [`free_target`]).
pub fn clone(o: &CloneOptions, p: &mut Progress) -> Result<PathBuf, ScmError> {
    let parent = std::path::absolute(&o.parent).unwrap_or_else(|_| o.parent.clone());
    let dir = match o.target_name.as_deref().filter(|n| !n.is_empty()) {
        Some(name) => parent.join(name),
        None => free_target(&parent, &target_name_from_url(&o.url)),
    };
    std::fs::create_dir_all(&parent)?;
    let args = clone_args(o, &dir);
    match stream_git(&parent, &args, p, REMOTE_TIMEOUT) {
        Ok(_) => Ok(dir),
        Err(ScmError::Git {
            args,
            code,
            stdout,
            stderr,
        }) => Err(ScmError::Git {
            args,
            code,
            stdout,
            stderr: clean_stderr(&stderr),
        }),
        Err(other) => Err(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_from_the_url() {
        for (url, name) in [
            ("https://github.com/a/b.git", "b"),
            ("git@github.com:a/b.git", "b"),
            ("https://x/y/", "y"),
            ("https://x/y///", "y"),
            ("https://x/a%20b.git", "a b"),
            ("C:\\x\\y.git", "y"),
            ("", "repository"),
            ("https://x/.git", "repository"),
            ("/", "repository"),
            ("plain", "plain"),
            // A reserved character's escape stays as written (`decodeURI`).
            ("https://x/a%2Fb.git", "a%2Fb"),
            // A malformed escape is `decodeURI`'s error: the text is used as it is.
            ("https://x/a%zz.git", "a%zz"),
            ("https://x/caf%C3%A9.git", "café"),
        ] {
            assert_eq!(target_name_from_url(url), name, "{url}");
        }
    }

    #[test]
    fn existing_folders_get_a_numeric_suffix_up_to_19() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        assert_eq!(free_target(p, "b"), p.join("b"));
        std::fs::create_dir(p.join("b")).unwrap();
        std::fs::create_dir(p.join("b-1")).unwrap();
        assert_eq!(free_target(p, "b"), p.join("b-2"));
        for n in 2..=19 {
            std::fs::create_dir(p.join(format!("b-{n}"))).unwrap();
        }
        // VS Code's loop stops at `s < 20`, so `b-19` is the last name, taken or not.
        assert_eq!(free_target(p, "b"), p.join("b-19"));
    }

    #[test]
    fn args_are_vs_codes() {
        let o = CloneOptions {
            url: "https://x/a b.git".into(),
            recursive: true,
            reference: Some("dev".into()),
            ..CloneOptions::default()
        };
        assert_eq!(
            clone_args(&o, Path::new("/p/a b")),
            [
                "clone",
                "https://x/a%20b.git",
                "/p/a b",
                "--progress",
                "--recursive",
                "--branch",
                "dev"
            ]
        );
        let plain = CloneOptions {
            url: "https://x/a.git".into(),
            ..CloneOptions::default()
        };
        assert_eq!(
            clone_args(&plain, Path::new("/p/a")),
            ["clone", "https://x/a.git", "/p/a", "--progress"]
        );
        // `encodeURI` keeps URL punctuation and encodes `%` and non-ASCII.
        assert_eq!(encode_uri("a b%c/é?x=1#f"), "a%20b%25c/%C3%A9?x=1#f");
    }

    #[test]
    fn progress_maps_the_four_phases_and_never_goes_back() {
        assert_eq!(progress_of("Counting objects: 100% (5/5), done.", 0), 10);
        assert_eq!(progress_of("Compressing objects:  50% (1/2)", 0), 15);
        assert_eq!(
            progress_of("Receiving objects:  50% (3/6), 1.00 KiB", 0),
            40
        );
        assert_eq!(progress_of("Resolving deltas: 100% (2/2), done.", 0), 100);
        assert_eq!(progress_of("remote: Enumerating objects: 5", 33), 33);
        // A lower value than `previous` returns `previous`.
        assert_eq!(progress_of("Receiving objects:  10% (1/9)", 40), 40);
        assert_eq!(progress_of("receiving OBJECTS: 7%", 0), 22);
    }

    #[test]
    fn any_line_gives_a_progress_without_panicking() {
        for line in [
            "",
            "%",
            "Receiving objects: 99999999999999999999999%",
            "Receiving objects:  %",
            "Resolving deltas: 100000%",
            "\0\u{1f600} Counting objects: -5%",
            &"Receiving objects: 5%".repeat(10_000),
        ] {
            let p = progress_of(line, 7);
            assert!((7..=100).contains(&p), "{p}");
        }
    }

    #[test]
    fn git_s_decoration_is_removed_from_an_error() {
        assert_eq!(
            clean_stderr(
                "Cloning into '/p/x'...\nERROR: Repository not found.\nfatal: Could not read from remote repository.\n"
            ),
            "Repository not found.\nfatal: Could not read from remote repository."
        );
        // The `ERROR:` prefix goes only at the very start, after the `Cloning` line is gone.
        assert_eq!(
            clean_stderr("Cloning into 'x'...\nfatal: nope\nERROR: later\n"),
            "fatal: nope\nERROR: later"
        );
        assert_eq!(clean_stderr("ERROR:   bad\n"), "bad");
    }
}
