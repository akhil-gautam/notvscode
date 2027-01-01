//! What an agent is given to read, the commits a split makes, and profile photos, against
//! real repositories. `gh` and `curl` are scripts of the test.
mod support;

use nv_scm::{
    Repository,
    ask::{Group, read_split},
    photos::{Tools, Want, photos},
};
use std::{os::unix::fs::PermissionsExt, path::Path};
use support::TestRepo;

fn open(t: &TestRepo) -> Repository {
    Repository::discover(&t.root).unwrap().unwrap()
}

fn started() -> TestRepo {
    let t = TestRepo::new();
    t.write("a.txt", "one\n");
    t.write("old.txt", "moves\n");
    t.commit_all("one");
    t
}

fn read(t: &TestRepo, file: &str) -> String {
    std::fs::read_to_string(t.root.join(file)).unwrap()
}

fn group(message: &str, files: &[&str]) -> Group {
    Group {
        message: message.into(),
        files: files.iter().map(|f| f.to_string()).collect(),
    }
}

#[test]
fn a_question_has_what_a_commit_would_take() {
    let t = started();
    let repo = open(&t);
    t.write("a.txt", "one\nstaged\n");
    t.git(&["add", "a.txt"]);
    t.write("new.txt", "brand new\n");
    t.write(".env", "TOKEN=hunter2\n");
    std::os::unix::fs::symlink("/etc/hosts", t.root.join("link")).unwrap();
    let staged = repo.working_text(false).unwrap();
    assert!(staged.contains("+staged") && !staged.contains("brand new"));
    let all = repo.working_text(true).unwrap();
    assert!(all.contains("+staged") && all.contains("New file new.txt\nbrand new"));
    assert!(!all.contains("hunter2"), "a secret was read");
    assert!(all.contains("New file link (large or not text)"), "{all}");
    // With nothing staged a commit takes everything.
    t.git(&["reset", "-q"]);
    assert!(repo.working_text(false).unwrap().contains("brand new"));
}

#[test]
fn a_change_has_its_commits_and_ignores_the_users_diff_settings() {
    let t = started();
    t.git(&["config", "diff.noprefix", "true"]);
    t.write(".env", "TOKEN=hunter2\n");
    t.write("a.txt", "two\n");
    t.commit_all("second");
    let text = open(&t).change_text("HEAD~", "HEAD", true).unwrap();
    assert!(text.starts_with("Commits:\n- second\n"), "{text}");
    assert!(text.contains("+two") && !text.contains("hunter2"));
}

#[test]
fn a_split_becomes_commits_and_can_be_taken_back() {
    let t = started();
    let repo = open(&t);
    let before = t.git(&["rev-parse", "HEAD"]).trim().to_string();
    t.write("a.txt", "one\ntwo\n");
    t.write("né w.txt", "new\n");
    t.git(&["mv", "old.txt", "moved.txt"]);
    let mut files = repo.changed_paths().unwrap();
    files.sort();
    assert_eq!(files, ["a.txt", "moved.txt", "né w.txt", "old.txt"]);
    let answer = r#"[{"message":"Move it","files":["old.txt","moved.txt"]},{"message":"Say two\n\nBecause.","files":["a.txt","né w.txt"]}]"#;
    let (groups, left) = read_split(answer, &files).unwrap();
    assert!(left.is_empty());
    repo.commit_groups(&groups).unwrap();
    assert_eq!(t.git(&["log", "--format=%s", "-n2"]), "Say two\nMove it\n");
    assert_eq!(t.git(&["status", "--porcelain"]), "");
    assert!(
        t.git(&["show", "--stat", "-M", "HEAD~"])
            .contains("old.txt => moved.txt")
    );
    repo.uncommit(&before).unwrap();
    assert_eq!(t.git(&["rev-parse", "HEAD"]).trim(), before);
    assert_eq!(read(&t, "a.txt"), "one\ntwo\n");
    assert_eq!(repo.changed_paths().unwrap().len(), 4);
}

#[test]
fn a_split_that_fails_leaves_everything_as_it_was() {
    let t = started();
    let repo = open(&t);
    t.write("a.txt", "one\nstaged\n");
    t.git(&["add", "a.txt"]);
    t.write("a.txt", "one\nstaged\nnot staged\n");
    t.write("b.txt", "b\n");
    let hooks = t.root.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    t.git(&["config", "core.hooksPath", hooks.to_str().unwrap()]);
    let hook = hooks.join("commit-msg");
    std::fs::write(&hook, "#!/bin/sh\n! grep -q bad \"$1\"\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let state = |t: &TestRepo| {
        (
            t.git(&["rev-parse", "HEAD"]),
            t.git(&["status", "--porcelain"]),
            t.git(&["diff", "--cached"]),
        )
    };
    let before = state(&t);
    let groups = [group("good", &["b.txt"]), group("bad", &["a.txt"])];
    assert!(repo.commit_groups(&groups).is_err());
    assert_eq!(state(&t), before);
    assert_eq!(read(&t, "a.txt"), "one\nstaged\nnot staged\n");
}

fn script(path: &Path, text: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{text}")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A `curl` that writes down its arguments, draws a picture for every `--output`, and answers
/// the public list with `list`.
fn tools(dir: &Path, list: &str) -> Tools {
    let log = dir.join("curl.log");
    std::fs::write(dir.join("list.json"), list).unwrap();
    script(
        &dir.join("curl"),
        &format!(
            "echo \"$@\" >> '{}'\ncase \"$*\" in *api.github.com*) cat '{}'; exit 0;; esac\nwhile [ $# -gt 0 ]; do if [ \"$1\" = --output ]; then printf '\\211PNG\\r\\n\\032\\n' > \"$2\"; shift; fi; shift; done\n",
            log.display(),
            dir.join("list.json").display()
        ),
    );
    Tools {
        gh: None,
        curl: dir.join("curl"),
        dir: dir.join("photos"),
    }
}

fn want(email: &str) -> Want {
    Want {
        email: email.into(),
        commit: None,
    }
}

#[test]
fn photos_come_from_github_once_and_then_from_the_cache() {
    let t = started();
    t.git(&["remote", "add", "origin", "git@github.com:o/n.git"]);
    let email = t.git(&["log", "-1", "--format=%aE"]).trim().to_string();
    let hash = t.git(&["rev-parse", "HEAD"]).trim().to_string();
    let dir = tempfile::tempdir().unwrap();
    let mut tools = tools(dir.path(), "[]");
    let asked = dir.path().join("gh.log");
    script(
        &dir.path().join("gh"),
        &format!(
            "echo \"$@\" >> '{}'\necho '{{\"data\":{{\"repository\":{{\"c0\":{{\"author\":{{\"user\":{{\"avatarUrl\":\"https://avatars.githubusercontent.com/u/7?s=64\"}}}}}}}}}}}}'\n",
            asked.display()
        ),
    );
    tools.gh = Some(dir.path().join("gh"));
    let repo = open(&t);
    let wants = [
        want(&email.to_uppercase()),
        want("9+me@users.noreply.github.com"),
    ];
    let found = photos(&repo, &tools, &wants);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|(_, p)| p.is_file()));
    let question = std::fs::read_to_string(&asked).unwrap();
    assert!(question.contains(&hash), "{question}");
    assert!(!question.contains(&email), "an address was sent");
    let log = std::fs::read_to_string(dir.path().join("curl.log")).unwrap();
    assert!(
        log.contains("/u/7?s=64") && log.contains("/u/9?s=64"),
        "{log}"
    );
    // The second time nobody is asked.
    assert_eq!(photos(&repo, &tools, &wants).len(), 2);
    assert_eq!(std::fs::read_to_string(&asked).unwrap(), question);
}

#[test]
fn without_gh_the_public_list_is_read_and_no_account_is_remembered() {
    let t = started();
    t.git(&["remote", "add", "origin", "https://github.com/o/n"]);
    let email = t.git(&["log", "-1", "--format=%aE"]).trim().to_string();
    let dir = tempfile::tempdir().unwrap();
    let list = format!(r#"[{{"commit":{{"author":{{"email":"{email}"}}}},"author":null}}]"#);
    let tools = tools(dir.path(), &list);
    let repo = open(&t);
    for _ in 0..2 {
        assert!(photos(&repo, &tools, &[want(&email)]).is_empty());
    }
    let log = std::fs::read_to_string(dir.path().join("curl.log")).unwrap();
    assert_eq!(log.lines().count(), 1, "{log}");
    assert!(log.contains("https://api.github.com/repos/o/n/commits"));
}

#[test]
fn a_repository_elsewhere_asks_nobody() {
    let t = started();
    t.git(&["remote", "add", "origin", "https://gitlab.com/o/n"]);
    let email = t.git(&["log", "-1", "--format=%aE"]).trim().to_string();
    let dir = tempfile::tempdir().unwrap();
    let tools = tools(dir.path(), "[]");
    assert!(photos(&open(&t), &tools, &[want(&email)]).is_empty());
    assert!(!dir.path().join("curl.log").exists());
}
