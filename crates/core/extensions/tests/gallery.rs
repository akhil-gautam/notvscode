//! The store's answers, from a store that is made up here.
use nv_extensions::{
    Curl, ExtensionId, Fetch, FetchError, Gallery, GalleryError, gallery::checksum,
};
use nv_process::CancelToken;
use semver::Version;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Fake {
    answers: HashMap<String, Vec<u8>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Fetch for Fake {
    fn get(&self, url: &str, _: &CancelToken) -> Result<Vec<u8>, FetchError> {
        self.asked.lock().unwrap().push(url.into());
        // By the part of the address that is there.
        let hit = self.answers.iter().find(|(k, _)| url.contains(k.as_str()));
        hit.map(|(_, v)| v.clone())
            .ok_or_else(|| FetchError::Failed(format!("404 {url}")))
    }

    fn download(
        &self,
        url: &str,
        to: &Path,
        _: u64,
        cancel: &CancelToken,
    ) -> Result<(), FetchError> {
        let bytes = self.get(url, cancel)?;
        std::fs::write(to, bytes).map_err(|e| FetchError::Failed(e.to_string()))
    }
}

fn id(s: &str) -> ExtensionId {
    ExtensionId::parse(s).unwrap()
}

fn version(of: &str, version: &str, engine: &str, pre: bool, needs: &[&str]) -> Value {
    let (publisher, name) = of.split_once('.').unwrap();
    let base = format!("https://open-vsx.org/api/{publisher}/{name}/{version}/file/");
    let needs: Vec<Value> = needs
        .iter()
        .map(|n| n.split_once('.').unwrap())
        .map(|(p, n)| json!({"namespace": p, "extension": n}))
        .collect();
    json!({
        "namespace": publisher, "name": name, "version": version, "preRelease": pre,
        "engines": {"vscode": engine}, "dependencies": needs, "bundledExtensions": [],
        "files": {"download": format!("{base}x.vsix"), "sha256": format!("{base}x.sha256")},
    })
}

fn gallery(of: &[(&str, Value)]) -> (Gallery, Arc<Mutex<Vec<String>>>) {
    let mut fake = Fake::default();
    fake.answers.insert(
        "targetPlatform=".into(),
        json!({"extensions": []}).to_string().into(),
    );
    for (at, answer) in of {
        let bytes = answer
            .as_str()
            .map_or_else(|| answer.to_string(), str::to_string);
        fake.answers.insert(at.to_string(), bytes.into());
        if at.starts_with("extensionId") {
            fake.answers.remove("targetPlatform=");
        }
    }
    let asked = fake.asked.clone();
    (
        Gallery::new(Box::new(fake), "darwin-arm64", Version::new(1, 143, 0)),
        asked,
    )
}

fn of(name: &str, target: &str) -> String {
    format!("extensionId={name}&targetPlatform={target}&")
}

#[test]
fn a_search_is_sent_safely_and_read() {
    let (g, asked) = gallery(&[(
        "api/-/search",
        json!({"extensions": [
            {"namespace": "a", "name": "b", "version": "1.0.0", "displayName": " ", "downloadCount": 5,
             "averageRating": 4.5, "verified": true, "description": "what it does",
             "files": {"icon": "https://open-vsx.org/api/a/b/icon.png"}},
            {"namespace": "a", "name": "c", "version": "1", "files": {"icon": "file:///etc/passwd"}},
            {"namespace": "../x", "name": "c"},
        ]}),
    )]);
    let c = CancelToken::new();
    let got = g.search(" c++ & \"é\"#", 50, &c).unwrap();
    assert_eq!(got.len(), 2, "a name that is none is left out");
    assert_eq!(got[0].display_name, "b", "without a title the name");
    assert!(got[0].verified && got[0].icon.is_some());
    assert_eq!(got[1].icon, None, "only addresses of the store");
    g.search("", 0, &c).unwrap();
    g.search("@category:\"programming languages\" go", 0, &c)
        .unwrap();
    let asked = asked.lock().unwrap();
    assert!(
        asked[0].contains("query=c%2B%2B%20%26%20%22%C3%A9%22%23&size=50&offset=50"),
        "{asked:?}"
    );
    assert!(asked[1].contains("sortBy=downloadCount"));
    assert!(asked[2].contains("query=go&"), "{asked:?}");
    assert!(asked[2].ends_with("&category=Programming%20Languages"));
}

#[test]
fn the_newest_finished_version_that_runs_here_is_taken() {
    let (mac, any) = (of("a.b", "darwin-arm64"), of("a.b", "universal"));
    let (g, _) = gallery(&[
        (
            &mac,
            json!({"extensions": [
                version("a.b", "3.0.0", "^1.144.0", false, &[]),
                version("a.b", "2.5.0", "^1.143.0", true, &[]),
                version("a.b", "2.9.0", "^1.100.0", false, &[]),
            ]}),
        ),
        (
            &any,
            json!({"extensions": [version("a.b", "2.10.0", "^1.100.0", false, &[])]}),
        ),
        (
            &of("only.pre", "darwin-arm64"),
            json!({"extensions": [version("only.pre", "0.2.0", "*", true, &[])]}),
        ),
        (&of("only.pre", "universal"), json!({"extensions": []})),
        (
            &of("too.new", "darwin-arm64"),
            json!({"extensions": [version("too.new", "1.0.0", "^1.200.0", false, &[])]}),
        ),
        (&of("too.new", "universal"), json!({"extensions": []})),
        (&of("no.such", "darwin-arm64"), json!({"extensions": []})),
        (&of("no.such", "universal"), json!({"extensions": []})),
    ]);
    let c = CancelToken::new();
    assert_eq!(
        g.release(&id("a.b"), &c).unwrap().version,
        Version::new(2, 10, 0)
    );
    assert!(
        g.release(&id("only.pre"), &c).unwrap().pre_release,
        "better than none"
    );
    assert!(matches!(
        g.release(&id("too.new"), &c),
        Err(GalleryError::NoVersion(_))
    ));
    assert!(matches!(
        g.release(&id("no.such"), &c),
        Err(GalleryError::Unknown(_))
    ));
}

fn one(name: &str, needs: &[&str]) -> [(String, Value); 2] {
    let v = version(name, "1.0.0", "*", false, needs);
    [
        (of(name, "darwin-arm64"), json!({"extensions": []})),
        (of(name, "universal"), json!({"extensions": [v]})),
    ]
}

#[test]
fn what_an_extension_needs_comes_first_and_once() {
    let mut answers: Vec<(String, Value)> = Vec::new();
    answers.extend(one("a.driver", &["a.base", "vscode.git", "a.have"]));
    answers.extend(one("a.base", &["a.driver"]));
    answers.push(("extension-control".into(), json!({"malicious": []})));
    let answers: Vec<(&str, Value)> = answers
        .iter()
        .map(|(k, v)| (k.as_str(), v.clone()))
        .collect();
    let (g, _) = gallery(&answers);
    let have = HashSet::from([id("A.Have")]);
    let plan = g.plan(&id("a.driver"), &have, &CancelToken::new()).unwrap();
    let names: Vec<String> = plan.iter().map(|r| r.id.to_string()).collect();
    assert_eq!(names, ["a.base", "a.driver"]);
}

#[test]
fn a_harmful_extension_is_refused_even_as_a_dependency() {
    let mut answers: Vec<(String, Value)> = Vec::new();
    answers.extend(one("a.fine", &["b.Bad"]));
    answers.extend(one("b.Bad", &[]));
    answers.push(("extension-control".into(), json!({"malicious": ["B.bad"]})));
    let answers: Vec<(&str, Value)> = answers
        .iter()
        .map(|(k, v)| (k.as_str(), v.clone()))
        .collect();
    let (g, _) = gallery(&answers);
    let e = g.plan(&id("a.fine"), &HashSet::new(), &CancelToken::new());
    assert!(matches!(e, Err(GalleryError::Harmful(h)) if h == id("b.bad")));
}

#[test]
fn a_download_must_have_the_stores_checksum() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("x.vsix");
    std::fs::write(&file, "the package").unwrap();
    let sum = checksum(&file).unwrap();
    assert_eq!(sum.len(), 64);
    for (sum, fine) in [
        (format!("{sum}  x.vsix\n"), true),
        ("0".repeat(64), false),
        (String::new(), false),
    ] {
        let mut answers: Vec<(String, Value)> = one("a.b", &[]).into();
        answers.push(("x.vsix".into(), json!("the package")));
        answers.push(("x.sha256".into(), json!(sum)));
        let answers: Vec<(&str, Value)> = answers
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();
        let (g, _) = gallery(&answers);
        let c = CancelToken::new();
        let r = g.release(&id("a.b"), &c).unwrap();
        let got = g.download(&r, &file, &c);
        assert_eq!(got.is_ok(), fine, "{sum:?} {got:?}");
    }
}

#[test]
fn pictures_are_fetched_once_and_only_pictures_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (g, asked) = gallery(&[("good.png", json!("GIF89a")), ("page.png", json!("<html>"))]);
    let at = |n: &str| format!("https://open-vsx.org/{n}");
    let urls = [
        at("good.png"),
        at("page.png"),
        at("gone.png"),
        "https://x/good.png".into(),
    ];
    for _ in 0..2 {
        let got = g.pictures(&urls[..], dir.path());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, urls[0]);
        assert_eq!(std::fs::read(&got[0].1).unwrap(), b"GIF89a");
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    let asked = asked.lock().unwrap();
    assert_eq!(
        asked.iter().filter(|u| u.contains("good")).count(),
        1,
        "{asked:?}"
    );
}

#[cfg(unix)]
#[test]
fn curl_is_kept_to_https_and_its_own_settings() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("curl");
    let script = "#!/bin/sh\ncase \"$*\" in *x/fail*) echo 'curl: (22) error: 404' >&2; exit 22;; *x/slow*) sleep 30;; esac\necho \"$*\"\n";
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let curl = Curl { program };
    let c = CancelToken::new();
    let said = String::from_utf8(curl.get("https://x/", &c).unwrap()).unwrap();
    assert!(said.starts_with("-q "), "{said}");
    assert!(
        said.contains("--proto =https --proto-redir =https"),
        "{said}"
    );
    assert!(said.trim_end().ends_with("--url https://x/"), "{said}");
    let e = curl.get("https://x/fail", &c).unwrap_err().to_string();
    assert!(e.ends_with("curl: (22) error: 404"), "{e}");
    let (began, stop) = (std::time::Instant::now(), c.clone());
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        stop.cancel();
    });
    assert!(matches!(
        curl.get("https://x/slow", &c),
        Err(FetchError::Cancelled)
    ));
    assert!(began.elapsed().as_secs() < 10, "stopped when asked");
}
