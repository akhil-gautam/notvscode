//! The commit input's text from the repository: the template after a commit (MERGE_MSG,
//! SQUASH_MSG, `commit.template`), comment stripping, and the stopped rebase's commit.
mod support;

use nv_scm::{
    Repository,
    input::{SystemConfig, TemplateCache, commit_template_path},
    strip_commit_message_comments,
};
use std::path::Path;
use support::TestRepo;

fn repo_of(t: &TestRepo) -> Repository {
    Repository::discover(&t.root)
        .unwrap()
        .expect("a repository")
}

#[test]
fn comments_are_stripped_as_the_extensions_regex_does() {
    let cases = [
        ("", ""),
        ("Subject\n\nBody\n", "Subject\n\nBody"),
        ("Subject\n# comment\nBody\n", "Subject\nBody"),
        // `^\s*#` runs over the blank lines before a comment.
        ("Subject\n\n\n# comment\n", "Subject"),
        ("a\n\n#x\nb", "a\nb"),
        ("  # indented comment\nText", "Text"),
        ("# only a comment", ""),
        (
            "Merge branch 'topic'\n\n# Conflicts:\n#\ta.txt\n",
            "Merge branch 'topic'",
        ),
        // A `#` inside a line is text.
        ("Fix #12\n", "Fix #12"),
        ("a\n#x\n#y\nb", "a\nb"),
    ];
    for (input, want) in cases {
        assert_eq!(strip_commit_message_comments(input), want, "{input:?}");
    }
}

#[test]
fn the_template_path_expands_home_and_takes_relative_paths_from_the_root() {
    let home = Path::new("/Users/me");
    let root = Path::new("/work/repo");
    assert_eq!(
        commit_template_path("~/t.txt", home, root),
        Path::new("/Users/me/t.txt")
    );
    assert_eq!(
        commit_template_path("~bob/t.txt\n", home, root),
        Path::new("/Users/bob/t.txt")
    );
    assert_eq!(
        commit_template_path("/abs/t.txt", home, root),
        Path::new("/abs/t.txt")
    );
    assert_eq!(
        commit_template_path(".github/t.txt", home, root),
        Path::new("/work/repo/.github/t.txt")
    );
}

#[test]
fn the_input_template_is_merge_msg_then_squash_msg_then_the_commit_template() {
    let t = TestRepo::new();
    t.write("a.txt", "one\n");
    t.commit_all("first");
    let r = repo_of(&t);
    assert_eq!(r.input_template(), "");
    // `commit.template`, relative to the root, comments stripped.
    t.write("tmpl.txt", "Template subject\n# a hint\n");
    t.git(&["config", "commit.template", "tmpl.txt"]);
    assert_eq!(r.input_template(), "Template subject");
    // SQUASH_MSG before the template, MERGE_MSG before both.
    std::fs::write(t.root.join(".git/SQUASH_MSG"), "Squashed\n# note\n").unwrap();
    assert_eq!(r.input_template(), "Squashed");
    std::fs::write(t.root.join(".git/MERGE_MSG"), "Merged\n").unwrap();
    assert_eq!(r.input_template(), "Merged");
    // A MERGE_MSG that is only comments is skipped.
    std::fs::write(t.root.join(".git/MERGE_MSG"), "# nothing\n").unwrap();
    assert_eq!(r.input_template(), "Squashed");
    // A template that cannot be read is "".
    std::fs::remove_file(t.root.join(".git/MERGE_MSG")).unwrap();
    std::fs::remove_file(t.root.join(".git/SQUASH_MSG")).unwrap();
    t.git(&["config", "commit.template", "missing.txt"]);
    assert_eq!(r.input_template(), "");
}

#[test]
fn a_stopped_rebase_has_its_commit_and_message() {
    let t = TestRepo::new();
    t.write("a.txt", "one\n");
    t.commit_all("first");
    t.git(&["checkout", "-q", "-b", "topic"]);
    t.write("a.txt", "topic\n");
    t.commit_all("topic change\n\nwith a body");
    t.git(&["checkout", "-q", "main"]);
    t.write("a.txt", "main\n");
    t.commit_all("main change");
    t.git(&["checkout", "-q", "topic"]);
    let r = repo_of(&t);
    assert_eq!(r.state().unwrap().rebase_commit, None);
    let _ = r.rebase("main").unwrap_err();
    let state = r.state().unwrap();
    assert!(state.rebase_in_progress);
    let commit = state.rebase_commit.expect("the rebase commit");
    assert_eq!(commit.message, "topic change\n\nwith a body");
    assert_eq!(
        commit.hash,
        t.git(&["rev-parse", "topic"]).trim(),
        "REBASE_HEAD is the commit being applied"
    );
    r.rebase_abort().unwrap();
    assert_eq!(r.state().unwrap().rebase_commit, None);
}

/// Give `path` a modification time `secs` after the epoch, so a change is seen whatever the
/// file system's time resolution.
fn stamp(path: &Path, secs: u64) {
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
        .unwrap();
}

#[test]
fn the_cached_template_is_read_again_only_when_a_file_it_depends_on_changed() {
    let t = TestRepo::new();
    t.write("a.txt", "one\n");
    t.commit_all("first");
    t.write("tmpl.txt", "Template subject\n");
    t.git(&["config", "commit.template", "tmpl.txt"]);
    let r = repo_of(&t);
    let (mut cache, system) = (TemplateCache::default(), SystemConfig::default());
    assert!(
        r.input_template_cached(&mut cache, &system),
        "the first call reads"
    );
    assert_eq!(cache.template(), "Template subject");
    assert!(
        !r.input_template_cached(&mut cache, &system),
        "nothing changed: no read"
    );
    assert!(!r.input_template_cached(&mut cache, &system));
    // The template file changes.
    t.write("tmpl.txt", "Other subject\n");
    stamp(&t.root.join("tmpl.txt"), 1_000);
    assert!(r.input_template_cached(&mut cache, &system));
    assert_eq!(cache.template(), "Other subject");
    assert!(!r.input_template_cached(&mut cache, &system));
    // A merge message appears, then goes.
    let merge = t.root.join(".git/MERGE_MSG");
    std::fs::write(&merge, "Merged\n").unwrap();
    assert!(r.input_template_cached(&mut cache, &system));
    assert_eq!(cache.template(), "Merged");
    assert!(!r.input_template_cached(&mut cache, &system));
    std::fs::remove_file(&merge).unwrap();
    assert!(r.input_template_cached(&mut cache, &system));
    assert_eq!(cache.template(), "Other subject");
    // The repository's config names another file.
    t.write("other.txt", "From other\n");
    t.git(&["config", "commit.template", "other.txt"]);
    stamp(&t.root.join(".git/config"), 2_000);
    assert!(r.input_template_cached(&mut cache, &system));
    assert_eq!(cache.template(), "From other");
    assert!(!r.input_template_cached(&mut cache, &system));
}

/// F2-m1: a merge message written while a read runs (here: just before `git config`, in the
/// first read of a template file) is read at the next call: the stamps are the ones taken
/// before the reads.
#[test]
fn a_merge_message_written_during_a_read_is_read_next_time() {
    let t = TestRepo::new();
    t.write("a.txt", "one\n");
    t.commit_all("first");
    t.write("tmpl.txt", "Template subject\n");
    t.git(&["config", "commit.template", "tmpl.txt"]);
    let r = repo_of(&t);
    let (mut cache, system) = (TemplateCache::default(), SystemConfig::default());
    let merge = t.root.join(".git/MERGE_MSG");
    assert!(r.input_template_cached_for_test(&mut cache, &system, || {
        std::fs::write(&merge, "Merged while reading\n").unwrap();
    }));
    assert_eq!(
        cache.template(),
        "Template subject",
        "read before it was written"
    );
    assert!(
        r.input_template_cached(&mut cache, &system),
        "the merge message changed a stamp taken before it"
    );
    assert_eq!(cache.template(), "Merged while reading");
}

/// F2-m2: in a linked worktree `git config` (no `--worktree`) writes the common dir's
/// `config`, not the worktree's git dir: a `commit.template` changed there is read again.
#[test]
fn a_linked_worktrees_template_follows_the_common_config() {
    let t = TestRepo::new();
    t.write("a.txt", "one\n");
    t.commit_all("first");
    let wt_parent = tempfile::tempdir().unwrap();
    let wt = wt_parent.path().join("wt");
    t.git(&["worktree", "add", "-q", "-b", "wt", wt.to_str().unwrap()]);
    std::fs::write(wt.join("tmpl.txt"), "Worktree subject\n").unwrap();
    std::fs::write(wt.join("other.txt"), "From other\n").unwrap();
    support::git(&wt, &["config", "commit.template", "tmpl.txt"]);
    let r = Repository::discover(&wt).unwrap().expect("the worktree");
    assert_ne!(
        r.git_dir(),
        t.root.join(".git"),
        "a linked worktree's git dir"
    );
    let (mut cache, system) = (TemplateCache::default(), SystemConfig::default());
    assert!(r.input_template_cached(&mut cache, &system));
    assert_eq!(cache.template(), "Worktree subject");
    assert!(!r.input_template_cached(&mut cache, &system));
    support::git(&wt, &["config", "commit.template", "other.txt"]);
    stamp(&t.root.join(".git/config"), 3_000);
    assert!(
        r.input_template_cached(&mut cache, &system),
        "the common config changed"
    );
    assert_eq!(cache.template(), "From other");
}

/// F3-m1: one [`SystemConfig`] asks git once, whatever the reads and caches that use it.
#[test]
fn the_system_config_is_asked_once_per_value() {
    let t = TestRepo::new();
    t.write("a.txt", "one\n");
    t.commit_all("first");
    let r = repo_of(&t);
    let system = SystemConfig::default();
    assert_eq!(system.lookups_for_test(), 0);
    for _ in 0..3 {
        // A fresh cache each time: a read that never landed.
        assert!(r.input_template_cached(&mut TemplateCache::default(), &system));
    }
    assert_eq!(system.lookups_for_test(), 1);
    let again = system.clone();
    assert!(r.input_template_cached(&mut TemplateCache::default(), &again));
    assert_eq!(system.lookups_for_test(), 1, "clones share the answer");
}
